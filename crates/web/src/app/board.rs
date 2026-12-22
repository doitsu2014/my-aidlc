//! The hub board: `/board` (New, Active and Done task columns), `/board/task/<id>` (intents and
//! usage) and `/board/intent/<id>` (status, stage cards, changes, runner, repos, audit, telemetry).
//! Titles, notes and artifact text are untrusted: they are only ever text nodes.

use super::changes::ChangesPanel;
use super::client::{
    confirm, copy_text, focus, local, reveal, spawn, use_session, ApiError, NavLink, Session,
};
use super::editor::MarkdownEditor;
use super::format::{
    answer_body, approve_body, back_body, board_label, capitalised, ci_checks, ci_rollup,
    close_warning, deploy_risks, description_count, description_error, dur, earlier_stages, full,
    gate_body, leads, merged_failing, needs_you, page_window, pending_questions, rail_label,
    rail_state, short, situation, type_chip, type_matches, uncommitted_repos, Act, BlockNotice,
    Decision, LiveLog, Need, NeedItem, NextStep, PageWindow, Situation, EVENTS_PAGE_SIZE,
    MODEL_CHOICES, REASON_REQUIRED_BACK, STRIP_MAX, TASK_TYPES,
};
use super::intent_status::StatusPanel;
use super::markdown::{self, DocBody, ViewToggle};
use super::settings::{rows_of, text};
use super::sidebar::{HubInfo, Tasks};
use super::stage_cards::StageCards;
use super::{or_error, ui, Badge, Card, Crumb, Field, Modal, PageBar, StageChip, StageRail};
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

/// The hub name for page titles (`/api/app`, loaded by the sidebar).
fn hub_name() -> Signal<String> {
    let hub = use_context::<HubInfo>().map(|HubInfo(h)| h);
    Signal::derive(move || {
        hub.and_then(|h| h.get())
            .map(|h| text(&h["name"]))
            .unwrap_or_default()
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
    let msg = RwSignal::new(String::new());
    let new_open = RwSignal::new(false);
    // `""` is All; otherwise a `TASK_TYPES` value.
    let type_filter = RwSignal::new(String::new());
    let name = hub_name();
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
    // The sidebar owns the one `/api/tasks` fetch; the Board only reads it. The type filter
    // narrows the columns only: Needs-you keeps every decision in view.
    let body = move || {
        let filter = type_filter.get();
        tasks.list.with(|l| match l {
            None => None,
            Some(Err(e)) => Some(ui! { <p class="m-0 err">{e.to_string()}</p> }.into_any()),
            Some(Ok(v)) => Some(
                ui! {
                    <NeedsYou items=needs_you(v) msg/>
                    <TaskColumns tasks=rows_of(v).into_iter().filter(|t| type_matches(t, &filter)).collect() new_open/>
                }
                .into_any(),
            ),
        })
    };
    let type_options = TASK_TYPES
        .map(|(value, label, _)| ui! { <option value=value>{format!("Type: {label}")}</option> })
        .collect_view();
    ui! {
        <main id="view-board">
            <PageBar title=Signal::derive(move || format!("Board · {}", name.get())) msg>
                <select aria-label="Filter tasks by type" on:change=move |ev| type_filter.set(event_target_value(&ev))>
                    <option value="">"Type: all"</option>{type_options}
                </select>
                <button type="button" class="btn btn-primary" aria-keyshortcuts="N" on:click=move |_| new_open.set(true)>"+ New task"</button>
            </PageBar>
            <div class="px-4 py-6 flex flex-col gap-6">
                <Suspense>{move || repo_list().map(|repos| ui! { <RepoBanner repos/> })}</Suspense>
                {body}
                <Modal title="New task" open=new_open wide=true>
                    {move || ui! { <NewTask repos=repo_list().unwrap_or_default() open=new_open/> }}
                </Modal>
            </div>
        </main>
    }
}

/// The Needs-you strip: the first `STRIP_MAX` items, then "+n more", which shows the rest in
/// place. Absent when nothing needs the reviewer.
#[component]
fn NeedsYou(items: Vec<NeedItem>, msg: RwSignal<String>) -> impl IntoView {
    let total = items.len();
    let expanded = RwSignal::new(false);
    let items = StoredValue::new(items);
    let cards = move || {
        let shown = if expanded.get() { total } else { STRIP_MAX };
        items.with_value(|items| {
            items
                .iter()
                .take(shown)
                .map(|item| ui! { <NeedCard item=item.clone() msg/> })
                .collect_view()
        })
    };
    let more = move || {
        (!expanded.get() && total > STRIP_MAX).then(|| {
            let label = format!("+{} more", total - STRIP_MAX);
            ui! { <button type="button" class="btn btn-ghost mt-2" on:click=move |_| expanded.set(true)>{label}</button> }
        })
    };
    (total > 0).then(|| {
        ui! {
            <section aria-label="Needs you">
                <div class="flex items-center gap-2 mb-2.5">
                    <h2 class="m-0 text-sm font-semibold">"Needs you"</h2>
                    <span class="badge warn plain">{total}</span>
                </div>
                <div class="inbox">{cards}</div>
                {more}
            </section>
        }
    })
}

/// One Needs-you card. Its action posts with an empty body; success refreshes the tasks (strip,
/// columns and sidebar count), an error goes to the page status line.
#[component]
fn NeedCard(item: NeedItem, msg: RwSignal<String>) -> impl IntoView {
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
    let NeedItem {
        need,
        id,
        title,
        stage,
        task_id,
        task_title,
        intents,
        reason,
        notice,
        situation,
    } = item;
    let badge = |state: &str| status_badge(situation, state);
    let head = |badge: AnyView, id: String| {
        ui! { <div class="flex items-center gap-2">{badge}<span class="flex-1"></span><span class="id">{id}</span></div> }
    };
    let chip = ui! { <StageChip stage/> };
    let intent = format!("/board/intent/{id}");
    let why = blocked_why(notice, reason);
    match need {
        Need::Input => ui! {
            <article class="card approve p-3 px-3.5">
                {head(badge("needs_input"), id)}
                <div class="font-semibold">{title}</div>
                <div class="flex items-center gap-1.5 text-xs text-muted">{chip}" · the session asked you"</div>
                <div class="flex items-center gap-2">
                    <a class="btn btn-sm btn-primary" href=session.link(&intent, "answer")>"Answer"</a>
                    <span class="text-xs text-subtle">{format!("{task_id} {task_title}")}</span>
                </div>
            </article>
        }
        .into_any(),
        Need::Awaiting => ui! {
            <article class="card approve p-3 px-3.5">
                {head(badge("awaiting_approval"), id)}
                <div class="font-semibold">{title}</div>
                <div class="flex items-center gap-1.5 text-xs text-muted">{chip}" gate"</div>
                <div class="flex items-center gap-2">
                    <a class="btn btn-sm btn-primary" href=session.link(&intent, "decision")>"Review"</a>
                    <span class="text-xs text-subtle">{format!("{task_id} {task_title}")}</span>
                </div>
            </article>
        }
        .into_any(),
        Need::Blocked => {
            let retry = format!("/api/intents/{id}/retry");
            let label = situation
                .filter(|s| s.act == Act::Post("retry"))
                .map_or("Retry", |s| s.action);
            // A failed push or commit, or a wrong repo set, is not something to tell the session.
            let to_fix = situation.is_some_and(|s| {
                matches!(
                    s.kind,
                    "push_refused_workflow" | "push_failed" | "commit_failed" | "repos_change"
                )
            });
            let lead = if to_fix {
                let status = session.link(&intent, "status");
                ui! { <a class="btn btn-sm btn-primary" href=status>"Open"</a> }.into_any()
            } else {
                let reply = session.link(&intent, "answer");
                ui! { <a class="btn btn-sm btn-primary" href=reply>"Reply"</a> }.into_any()
            };
            let open = (!to_fix)
                .then(|| ui! { <NavLink class="btn btn-sm btn-ghost" href=intent>"Open"</NavLink> });
            ui! {
                <article class="card p-3 px-3.5">
                    {head(badge("blocked"), id)}
                    <div class="font-semibold">{title}</div>
                    <div class="flex items-center gap-1.5 text-xs text-muted">{chip}</div>
                    {why}
                    <div class="flex items-center gap-2">
                        {lead}
                        <button type="button" class="btn btn-sm" on:click=move |_| act(retry.clone())>{label}</button>
                        {open}
                    </div>
                </article>
            }
            .into_any()
        }
        Need::ReadyToClose => {
            let done = format!("/api/tasks/{id}/done");
            ui! {
                <article class="card p-3 px-3.5">
                    {head(ui! { <span class="badge ok">"ready to close"</span> }.into_any(), id)}
                    <div class="font-semibold">{title}</div>
                    <div class="text-xs text-muted">{format!("All {intents} intents done or closed")}</div>
                    <div class="flex items-center gap-2">
                        <button type="button" class="btn btn-sm btn-primary" on:click=move |_| act(done.clone())>"Mark Done"</button>
                    </div>
                </article>
            }
            .into_any()
        }
    }
}

/// A blocked card's why: the notice's headline (two lines at most) opens the full runner reason
/// and the first next step. The full reason is in the page whether it is open or not.
fn blocked_why(notice: Option<BlockNotice>, reason: String) -> Option<AnyView> {
    if notice.is_none() && reason.is_empty() {
        return None;
    }
    let (headline, first) = match notice {
        Some(n) => (n.headline, n.next_steps.into_iter().next()),
        None => ("Why it is blocked".to_owned(), None),
    };
    Some(
        ui! {
            <details class="text-xs">
                <summary class="line-clamp-2">{headline}</summary>
                <div class="text-muted whitespace-pre-wrap break-words mt-1">{reason}</div>
                {first.map(|s| ui! { <div class="mt-1">{next_step_view(s)}</div> })}
            </details>
        }
        .into_any(),
    )
}

/// Where an intent stands, as every page says it; the raw state when the kind is unknown.
fn status_badge(situation: Option<&Situation>, state: &str) -> AnyView {
    match situation {
        Some(s) => ui! { <span class=format!("badge {}", s.tone)>{s.board}</span> }.into_any(),
        None => ui! { <Badge state=state.to_owned()/> }.into_any(),
    }
}

/// One next step: a link when a page helps, else its text.
pub fn next_step_view(step: NextStep) -> AnyView {
    match step.href {
        Some(href) => ui! { <a href=href>{step.label}</a> }.into_any(),
        None => ui! { <span>{step.label}</span> }.into_any(),
    }
}

/// The New, Active and Done columns, newest task first. Done shows its newest card, then
/// "Show n more". An empty New column offers to create the first task.
#[component]
fn TaskColumns(tasks: Vec<Value>, new_open: RwSignal<bool>) -> impl IntoView {
    let cols = ["New", "Active", "Done"]
        .map(|status| {
            let list: Vec<Value> = tasks
                .iter()
                .filter(|t| t["status"] == status)
                .rev()
                .cloned()
                .collect();
            let count = list.len();
            let cards = if count == 0 {
                empty_column(status, new_open)
            } else if status == "Done" {
                ui! { <DoneCards list/> }.into_any()
            } else {
                list.into_iter()
                    .map(|t| ui! { <TaskCard t/> })
                    .collect_view()
                    .into_any()
            };
            ui! {
                <section class="col" aria-label=status>
                    <div class="col-hd">{status}" "<span class="n">{count}</span></div>
                    {cards}
                </section>
            }
        })
        .collect_view();
    ui! { <div class="kanban">{cols}</div> }
}

/// The placeholder of an empty column.
fn empty_column(status: &str, new_open: RwSignal<bool>) -> AnyView {
    match status {
        "New" => ui! {
            <div class="text-subtle text-center p-6 text-xs flex flex-col items-center gap-2">
                "No tasks."
                <button type="button" class="btn btn-ghost" on:click=move |_| new_open.set(true)>"Create the first task"</button>
            </div>
        }
        .into_any(),
        "Active" => ui! { <p class="m-0 text-subtle text-center p-6 text-xs">"Nothing running"</p> }.into_any(),
        _ => ui! { <p class="m-0 text-subtle text-center p-6 text-xs">"—"</p> }.into_any(),
    }
}

/// The Done column's cards: the newest, then "Show n more", which shows the rest in place.
#[component]
fn DoneCards(list: Vec<Value>) -> impl IntoView {
    let total = list.len();
    let expanded = RwSignal::new(false);
    let list = StoredValue::new(list);
    let cards = move || {
        let shown = if expanded.get() { total } else { 1 };
        list.with_value(|l| {
            l.iter()
                .take(shown)
                .map(|t| ui! { <TaskCard t=t.clone()/> })
                .collect_view()
        })
    };
    let more = move || {
        (!expanded.get() && total > 1).then(|| {
            let label = format!("Show {} more", total - 1);
            ui! { <button type="button" class="btn btn-ghost justify-center" on:click=move |_| expanded.set(true)>{label}</button> }
        })
    };
    ui! { {cards}{more} }
}

/// A task: title link and id, description, one stage rail per intent (from the list's
/// `intents_detail`, no fetch of its own), repo chips and the intent count.
#[component]
fn TaskCard(t: Value) -> impl IntoView {
    let id = text(&t["id"]);
    let done = t["status"] == "Done";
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
        <article class="card tcard p-3" class:opacity-75=done>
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
                <span class="text-subtle">{count}</span>
            </div>
        </article>
    }
}

fn tone_text(tone: &str) -> &'static str {
    match tone {
        "err" => "text-err",
        "warn" => "text-warn",
        _ => "text-muted",
    }
}

/// The task's type as a badge; nothing for an untyped task.
fn type_badge(t: &Value) -> Option<impl IntoView> {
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

/// How much of the description limit is used, once it matters.
#[component]
fn DescriptionCount(text: RwSignal<String>) -> impl IntoView {
    let over = move || text.with(|t| description_error(t).is_some());
    let count = move || text.with(|t| description_count(t));
    move || {
        count().map(|c| {
            ui! { <p class="m-0 text-xs" class:text-err=over class:text-muted=move || !over()>{c}</p> }
        })
    }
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
    // The app's own message, not the browser's: the title has no `required` attribute.
    let tried = RwSignal::new(false);
    let invalid = move || tried.get() && title.with(|t| t.trim().is_empty());
    // The Create button and the description's `:w` / `:wq` / `:x`.
    let create = move || {
        let t = title.get_untracked().trim().to_owned();
        if t.is_empty() {
            return tried.set(true);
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
        <form class="flex flex-col gap-4" on:submit=submit>
            <RepoBanner repos=repos.clone()/>
            <Field label="Title">
                <input maxlength="200" aria-required="true" class="aria-invalid:border-err" bind:value=title
                    aria-invalid=move || invalid().then_some("true") aria-describedby=move || invalid().then_some("title-error")/>
                {move || invalid().then(|| ui! { <span class="err text-xs normal-case tracking-normal" id="title-error">"Title is required."</span> })}
            </Field>
            <TypePicker kind/>
            <MarkdownEditor label="Description" value=description large=true placeholder="What should change, and why?"
                on_write=Callback::new(move |()| create()) on_quit=Callback::new(quit)/>
            <DescriptionCount text=description/>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            <div class="flex justify-end gap-2">
                <button type="button" class="btn btn-ghost" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn btn-primary" disabled=invalid>"Create task"</button>
            </div>
        </form>
    }
}

// --- usage tiles (task and intent telemetry) ---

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

#[component]
fn UsageTiles(tot: Value) -> impl IntoView {
    let partial = tot["partial"] == true;
    let tiles = TOKENS
        .iter()
        .zip(TOKEN_LABELS)
        .map(|(k, label)| {
            let v = tot[*k].as_f64().map_or_else(|| "unknown".to_owned(), |n| full(n) + if partial { " *" } else { "" });
            ui! { <div class="card p-4 tile"><span class="tile-label">{format!("{label} tokens")}</span><strong class="tile-num">{v}</strong></div> }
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
        <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">{tiles}</div>
        <p class="m-0 text-xs text-muted">{note}</p>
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
                {move || tot.get().flatten().map(|tot| ui! { <UsageTiles tot/> })}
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
    let go = StoredValue::new_local(super::client::use_navigate_keep_hash());
    let delete = move |t: Value| {
        let tid = text(&t["id"]);
        if !confirm(&delete_question(&t)) {
            return;
        }
        let go = go.get_value();
        spawn(async move {
            match session
                .send("DELETE", &format!("/api/tasks/{tid}"), &json!({}))
                .await
            {
                Ok(_) => go("/board"),
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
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
    let kind = move || task.get().and_then(Result::ok).and_then(|t| type_badge(&t));
    let actions = move || {
        task.get().and_then(Result::ok).map(|t| {
            let open = (t["status"] != "Done").then(|| {
                let label = if t["suggest_done"] == true { "Mark Done? Confirm" } else { "Mark Done" };
                let t = t.clone();
                ui! {
                    <button type="button" class="btn-primary" on:click=move |_| add_open.set(true)>"+ Add intent"</button>
                    <button type="button" on:click=move |_| mark_done(t.clone())>{label}</button>
                }
            });
            ui! {
                {open}
                <button type="button" on:click=move |_| edit_open.set(true)>"Edit"</button>
                <button type="button" class="btn-danger" on:click=move |_| delete(t.clone())>"Delete"</button>
            }
        })
    };
    let body = move || {
        task.get().map(|r| {
            or_error(r, |t| {
                let names: Vec<String> = repo_list().iter().map(|r| text(&r["name"])).collect();
                let hints: Vec<String> = rows_of(&t["repo_hints"]).iter().map(|h| if names.contains(&text(h)) { text(h) } else { format!("{} (removed)", text(h)) }).collect();
                let detail = rows_of(&t["intents_detail"]);
                let ids: Vec<String> = detail.iter().map(|i| text(&i["id"])).collect();
                let rows = if detail.is_empty() {
                    ui! { <tr><td colspan="6" class="label">"No intents yet."</td></tr> }.into_any()
                } else {
                    detail
                        .iter()
                        .map(|i| ui! { <IntentRow i=i.clone() reload msg/> })
                        .collect_view()
                        .into_any()
                };
                ui! {
                    <div class="card p-4 flex flex-col gap-1">
                        <span>{format!("Status: {}", text(&t["status"]))}</span>
                        <span class="label">{format!("Repo hints: {}", if hints.is_empty() { "none".to_owned() } else { hints.join(", ") })}</span>
                        {Some(text(&t["description"])).filter(|d| !d.is_empty()).map(|d| ui! { <TaskDescription text=d/> })}
                    </div>
                    <Card title="Intents">
                        <div class="overflow-x-auto"><table class="stacked w-full border-collapse">
                            <thead><tr><th>"Intent"</th><th>"Title"</th><th>"Stage"</th><th>"Status"</th><th>"Repos"</th><th><span class="sr-only">"Actions"</span></th></tr></thead>
                            <tbody>{rows}</tbody>
                        </table></div>
                    </Card>
                    <Usage ids/>
                }
            })
        })
    };
    ui! {
        <main id="view-task">
            <PageBar title msg parent=BOARD_CRUMB>
                <div class="flex gap-2 items-center"><Suspense>{kind}{actions}</Suspense></div>
            </PageBar>
            <div class="px-4 py-6 flex flex-col gap-6">
                <Suspense>{move || repos.get().and_then(Result::ok).map(|v| ui! { <RepoBanner repos=rows_of(&v["repos"])/> })}</Suspense>
                <Suspense>{body}</Suspense>
                <Modal title="Add intent" open=add_open>
                    {move || task.get().and_then(Result::ok).map(|t| ui! { <AddIntent t repos=repo_list() open=add_open reload/> })}
                </Modal>
                <Modal title="Edit task" open=edit_open wide=true>
                    {move || edit_open.get().then(|| task.get().and_then(Result::ok).map(|t| ui! { <EditTask t repos=repo_list() open=edit_open reload/> })).flatten()}
                </Modal>
            </div>
        </main>
    }
}

/// What Delete asks: that it is final, and what happens to the task's open intents.
fn delete_question(t: &Value) -> String {
    let tid = text(&t["id"]);
    let open = rows_of(&t["intents_detail"])
        .iter()
        .filter(|i| !matches!(i["stage"].as_str(), Some("done" | "closed")))
        .count();
    if open == 0 {
        format!("Delete {tid}? This cannot be undone.")
    } else {
        format!("Delete {tid}? Its {open} open intent(s) will be closed without opening a pull request, and any running session stopped. This cannot be undone.")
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
    let invalid = move || title.with(|t| t.trim().is_empty());
    let save = move || {
        if invalid() {
            return;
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
        <form class="flex flex-col gap-4" on:submit=submit>
            <Field label="Title">
                <input maxlength="200" aria-required="true" class="aria-invalid:border-err" bind:value=title
                    aria-invalid=move || invalid().then_some("true")/>
            </Field>
            <TypePicker kind/>
            <MarkdownEditor label="Description" value=description large=true placeholder="What should change, and why?"
                on_write=Callback::new(move |()| write()) on_quit=Callback::new(move |_: bool| open.set(false))/>
            <DescriptionCount text=description/>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-xs text-muted">"New repo hints apply to intents added from now on; started intents keep their repos."</p>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            <div class="flex justify-end gap-2">
                <button type="button" class="btn btn-ghost" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn btn-primary" disabled=invalid>"Save"</button>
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
        <form class="flex flex-col gap-4" on:submit=submit>
            <RepoBanner repos=repos.clone()/>
            <Field label="Intent title"><input id="intent-title" required maxlength="200" bind:value=title/></Field>
            <SuggestTitle task title/>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            <div class="flex gap-2">
                <button type="button" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn-primary">"Add intent"</button>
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
    let session = use_session();
    let params = use_params_map();
    let id = move || params.with(|p| p.get("id").unwrap_or_default());
    let reload = RwSignal::new(0);
    let intent = LocalResource::new(move || {
        reload.track();
        let id = id();
        async move { session.get(&format!("/api/intents/{id}")).await }
    });
    let msg = RwSignal::new(String::new());
    let telemetry = RwSignal::new(false);
    let body = move || {
        intent
            .get()
            .map(|r| or_error(r, |s| ui! { <IntentPage s reload telemetry/> }))
    };
    ui! {
        <main id="view-intent">
            <PageBar title=Signal::derive(id) msg parent=BOARD_CRUMB>
                <div class="seg" role="group" aria-label="Intent view">
                    <button type="button" aria-pressed=move || (!telemetry.get()).to_string() on:click=move |_| telemetry.set(false)>"Stages"</button>
                    <button type="button" aria-pressed=move || telemetry.get().to_string() on:click=move |_| telemetry.set(true)>"Telemetry"</button>
                </div>
            </PageBar>
            <div class="px-4 py-6 flex flex-col gap-4">
                <Suspense>{body}</Suspense>
            </div>
        </main>
    }
}

/// One intent's page body: the header, then the Stages or Telemetry view.
#[component]
fn IntentPage(s: Value, reload: RwSignal<u32>, telemetry: RwSignal<bool>) -> impl IntoView {
    let id = text(&s["id"]);
    let stages = s.clone();
    ui! {
        <IntentHeader s=s.clone()/>
        <Show when=move || !telemetry.get() fallback=move || ui! { <Telemetry id=id.clone()/> }>
            <StagesTab s=stages.clone() reload/>
        </Show>
    }
    .into_any()
}

/// The intent header: id and state badge, the title (an `h2`: the page bar's `#page-title` is the
/// page's one `h1`), and the task, repos (or repo hints) and AI profile of the running stage.
#[component]
fn IntentHeader(s: Value) -> impl IntoView {
    let state = [&s["runner"]["state"], &s["stage"]]
        .into_iter()
        .find_map(Value::as_str)
        .unwrap_or_default();
    let badge = status_badge(situation(&s), state);
    let chips = |list: Vec<Value>| {
        list.iter()
            .map(|r| ui! { <span class="chip">{repo_name(r)}</span> })
            .collect_view()
    };
    let mut meta: Vec<AnyView> = Vec::new();
    if let Some(t) = s["task"].as_str() {
        let (href, t) = (format!("/board/task/{t}"), t.to_owned());
        meta.push(ui! { <span>"Task "<NavLink href>{t}</NavLink></span> }.into_any());
    }
    let (repos, hints) = (rows_of(&s["repos"]), rows_of(&s["repo_hints"]));
    if !repos.is_empty() {
        meta.push(ui! { <span class="inline-flex flex-wrap items-center gap-1">"Repos "{chips(repos)}</span> }.into_any());
    } else if !hints.is_empty() {
        meta.push(ui! { <span class="inline-flex flex-wrap items-center gap-1">"Repo hints "{chips(hints)}</span> }.into_any());
    }
    let ai = &s["runner"]["ai"][text(&s["runner"]["stage"])];
    if let Some(model) = ai["model"].as_str() {
        let (profile, model) = (text(&ai["profile"]), model.to_owned());
        meta.push(ui! { <span>"AI profile "<b>{profile}</b>" · session "<span class="font-mono">{model}</span></span> }.into_any());
        if let Some(sub) = ai["stage_agent"]["model"].as_str() {
            let (name, sub) = (agent_name(&ai["stage_agent"]), sub.to_owned());
            meta.push(
                ui! { <span>{name}" "<span class="font-mono">{sub}</span></span> }.into_any(),
            );
        }
    }
    let meta = meta
        .into_iter()
        .enumerate()
        .map(|(i, part)| ui! { {(i > 0).then_some(" · ")}{part} })
        .collect_view();
    let removal = s["removal"]["at"].as_str().map(|at| {
        let day = local(at).chars().take(10).collect::<String>();
        let by = text(&s["removal"]["by"]);
        ui! { <p id="removal" class="m-0 text-sm text-muted">{format!("Removed from Monitor by {by} on {day}. Its worktrees were deleted.")}</p> }
    });
    ui! {
        <header class="flex flex-col gap-1">
            <div class="flex items-center gap-2">
                <span class="font-mono text-xs font-medium text-subtle">{text(&s["id"])}</span>
                {badge}
            </div>
            <h2 class="m-0 text-[22px] font-[650] tracking-tight">{text(&s["title"])}</h2>
            <div class="flex flex-wrap items-center gap-x-1 gap-y-1 text-sm text-muted">{meta}</div>
            {removal}
        </header>
    }
}

/// The Stages view: the status with its actions, the stage cards with the open report, the
/// changes, then the operations band (the runner beside the repos and the work in progress), the
/// past answers and the audit. Below 1100px each band is one column, in DOM order.
#[component]
fn StagesTab(s: Value, reload: RwSignal<u32>) -> impl IntoView {
    let kind = situation(&s).map_or("", |k| k.kind);
    // The status panel shows the extension error unless something more pressing leads it.
    let extensions = (kind != "extensions_invalid" && !finished(&s))
        .then(|| s["extension_error"].as_str())
        .flatten()
        .map(|e| ui! { <div role="alert" class="card callout err p-4">{format!("Extensions: {e}")}</div> });
    // The status panel holds the follow-up and the reply form while they are what to do next.
    let follow_up = (kind != "ci_failed_after_merge").then(|| ui! { <FollowUpPanel s=s.clone()/> });
    let answers = (pending_questions(&s).is_none() && s["runner"]["state"] != "blocked")
        .then(|| ui! { <AskPanel s=s.clone() reload/> });
    ui! {
        <div class="flex flex-col gap-4 min-w-0">
            <StatusPanel s=s.clone() reload/>
            {extensions}
            <StageCards s=s.clone()/>
            <ChangesPanel id=text(&s["id"])/>
            <div class="grid grid-cols-[minmax(0,1fr)] min-[1100px]:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] gap-4 items-stretch">
                <RunnerPanel s=s.clone() reload/>
                <div class="flex flex-col gap-4 min-w-0">
                    {follow_up}
                    <AffectedRepos repos=rows_of(&s["repos"])/>
                    <WipPanel s=s.clone() reload/>
                </div>
            </div>
            {answers}
            <Audit history=rows_of(&s["history"])/>
        </div>
    }
    .into_any()
}

/// The intent ended: no stage runs any more.
pub fn finished(s: &Value) -> bool {
    matches!(s["stage"].as_str(), Some("done" | "closed"))
}

/// The last path segment: `spec.md` of `.dtech-aidlc/intents/x/spec.md`.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The task description: Markdown in Preview, the raw text in Source.
#[component]
fn TaskDescription(text: String) -> impl IntoView {
    ui! {
        <div class="flex flex-col gap-2 min-w-0">
            <div class="flex"><ViewToggle/></div>
            <div class="task-content"><DocBody text markdown=true/></div>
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
        return ui! { <Card title="Audit"><p class="m-0 label">"No decisions yet."</p></Card> }
            .into_any();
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
                .map(|n| ui! { <div class="text-xs text-muted">{format!("\"{n}\"")}</div> });
            let revision = e["revision"]
                .as_str()
                .map(|r| short(Some(r)))
                .unwrap_or_default();
            let when = joined([local(e["at"].as_str().unwrap_or("")), revision]);
            ui! {
                <div data-stage=data_stage data-action=data_action>
                    <b>{action}</b>" "{stage}" · "<span class="text-muted">{who}</span>
                    {said}
                    <div class="text-xs text-subtle font-mono">{when}</div>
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
    ui! { <Card title="Audit"><div class="tl">{entries}</div>{older}</Card> }.into_any()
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
        <div class="overflow-auto max-h-[70vh]"><DocBody text=preview markdown=true/></div>
    }
}

/// P2d R21: per-stage `ext: hub · <rev>` / `ext: repo · <rev>` badges; a click opens the stage's
/// resolved brief. `ext_stale` gets its own note.
#[component]
pub fn ExtBadges(id: String, r: Value) -> impl IntoView {
    let session = use_session();
    let x = r["extensions"].clone();
    let stale = r["ext_stale"] == true;
    let open = RwSignal::new(false);
    let brief = RwSignal::new(None::<Result<Value, ApiError>>);
    let stage = text(&r["stage"]);
    let path = format!("/api/intents/{id}/extensions/{stage}");
    let show = move |_| {
        let path = path.clone();
        open.set(true);
        spawn(async move { brief.set(Some(session.get(&path).await)) });
    };
    let badge = |layer: &str, label: &str| {
        x[layer].as_str().map(|rev| {
            let text = format!("{label}{}", short(Some(rev)));
            let show = show.clone();
            ui! { <button type="button" class="chip" title=rev.to_owned() on:click=show>{text}</button> }
        })
    };
    let any = x["hub"].is_string() || x["repo"].is_string() || stale;
    let title = format!("{stage} · resolved brief");
    let body = move || {
        brief
            .get()
            .map(|r| or_error(r, |b| ui! { <ResolvedBrief b/> }))
    };
    any.then(|| {
        ui! {
            <div class="flex flex-wrap gap-2 items-center">
                {badge("hub", "ext: hub · ")}
                {badge("repo", "ext: repo · ")}
                {stale.then(|| ui! { <span class="text-xs err">"Extensions changed since this stage reported; refresh the brief and report again."</span> })}
            </div>
            <Modal title=title open>
                {body}
                <div class="flex gap-2"><button type="button" on:click=move |_| open.set(false)>"Close"</button></div>
            </Modal>
        }
    })
}

/// An agent's name without the common prefix: `loop-manager`, `designer`.
fn agent_name(a: &Value) -> String {
    let name = a["agent"].as_str().unwrap_or_default();
    name.strip_prefix("dtech-aidlc-").unwrap_or(name).to_owned()
}

/// The runner: state badge, key/value facts, the next-run model and the live log. Why it stopped
/// and what to do about it are in the status panel.
#[component]
fn RunnerPanel(s: Value, reload: RwSignal<u32>) -> impl IntoView {
    let msg = RwSignal::new(String::new());
    let id = text(&s["id"]);
    let run = s["runner"].clone();
    let stage = text(&s["stage"]);
    let finished = finished(&s);
    let head = |state: String, run_stage: String, actions: AnyView| {
        ui! {
            <div class="flex flex-wrap items-center gap-2">
                <h2 class="card-title m-0">"Runner"</h2><Badge state/><StageChip stage=run_stage/>
                <span class="flex-1"></span>{actions}
            </div>
        }
    };
    let status = move || ui! { <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p> };
    if run.is_null() {
        if finished {
            return ().into_any();
        }
        let note = format!("Not run by the runner. Run queues it at stage {stage}; sessions run claude -p and cost tokens.");
        return ui! {
            <section class="card p-4 flex flex-col gap-3 min-w-0">
                {head("not run".to_owned(), String::new(), ().into_any())}
                <p class="m-0 label">{note}</p>
                <ModelPicker id=id.clone() current=text(&s["model"]) reload msg/>
                {status()}
            </section>
        }
        .into_any();
    }
    let pause = ui! { <PauseButton id=id.clone() runner=text(&run["state"]) reload msg/> };
    let dash = |v: &Value| if v.is_null() { "-".to_owned() } else { text(v) };
    let elapsed = run["elapsed_ms"]
        .as_f64()
        .map_or_else(|| "-".to_owned(), dur);
    let run_stage = text(&run["stage"]);
    let ai = &run["ai"][&run_stage];
    // The main session and the stage agent it runs each have a model. Runs recorded before
    // 2.34 have only the session's.
    let model = [("Session", ai), ("Subagent", &ai["stage_agent"])].map(|(kind, a)| {
        a["model"].as_str().map(|m| {
            let label = match agent_name(a) {
                n if n.is_empty() => format!("{kind} model"),
                n => format!("{kind} model ({n})"),
            };
            let source = format!("{} · {}", text(&ai["profile"]), text(&a["model_source"]));
            ui! { <div><dt>{label}</dt><dd class="font-mono" title=source>{m.to_owned()}</dd></div> }
        })
    });
    let model = model.into_iter().flatten().collect_view();
    let facts = ui! {
        <dl class="stats">
            <div><dt>"Stage"</dt><dd>{run_stage.clone()}</dd></div>
            <div><dt>"Elapsed"</dt><dd>{elapsed}</dd></div>
            <div><dt>"Retries"</dt><dd>{dash(&run["retries"])}</dd></div>
            <div><dt>"PID"</dt><dd class="font-mono">{dash(&run["pid"])}</dd></div>
            {model}
        </dl>
    }
    .into_any();
    let picker = (!finished)
        .then(|| ui! { <ModelPicker id=id.clone() current=text(&s["model"]) reload msg/> });
    ui! {
        <section class="card p-4 flex flex-col gap-3 min-w-0">
            {head(text(&run["state"]), run_stage.clone(), pause.into_any())}
            {facts}
            {picker}
            <LivePanel id=id.clone() state=text(&run["state"]) tail=text(&run["log_tail"]) reload/>
            {status()}
        </section>
    }
    .into_any()
}

/// The session's questions as a survey (runner `needs_input`), or a reply box when the run is
/// blocked without questions; the answers so far in a fold. Sending records the answers in
/// `answers.md` and queues the intent again.
#[component]
pub fn AskPanel(s: Value, reload: RwSignal<u32>) -> impl IntoView {
    let session = use_session();
    let id = text(&s["id"]);
    let pending = pending_questions(&s);
    let blocked = s["runner"]["state"] == "blocked";
    let history = s["ask"]["answers"].as_str().map(str::to_owned);
    if pending.is_none() && !blocked && history.is_none() {
        return ().into_any();
    }
    let msg = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let note = RwSignal::new(String::new());
    let questions = pending
        .as_ref()
        .map(|q| rows_of(&q["questions"]))
        .unwrap_or_default();
    let picks: Vec<(String, RwSignal<Vec<String>>, RwSignal<String>)> = questions
        .iter()
        .map(|q| {
            (
                text(&q["id"]),
                RwSignal::new(Vec::new()),
                RwSignal::new(String::new()),
            )
        })
        .collect();
    let fields = questions
        .iter()
        .zip(picks.iter())
        .map(|(q, (qid, sel, other))| {
            let (sel, other) = (*sel, *other);
            let multi = q["multi"] == true;
            let kind = if multi { "checkbox" } else { "radio" };
            let options = rows_of(&q["options"])
                .iter()
                .map(|o| {
                    let o = text(o);
                    let (o1, o2, name) = (o.clone(), o.clone(), format!("ask-{qid}"));
                    ui! {
                        <label class="flex items-center gap-2 text-sm">
                            <input type=kind name=name prop:checked=move || sel.with(|v| v.contains(&o1))
                                on:change=move |ev| {
                                    let on = event_target_checked(&ev);
                                    sel.update(|v| {
                                        if !multi { v.clear(); }
                                        v.retain(|x| *x != o2);
                                        if on { v.push(o2.clone()); }
                                    });
                                }/>
                            <span>{o}</span>
                        </label>
                    }
                })
                .collect_view();
            let free = (q["other"] != false).then(|| {
                let hint = if q["options"].as_array().is_some_and(|a| !a.is_empty()) {
                    "Or write your own answer"
                } else {
                    "Your answer"
                };
                ui! { <input type="text" maxlength="2000" placeholder=hint aria-label=hint prop:value=move || other.get() on:input=move |ev| other.set(event_target_value(&ev))/> }
            });
            ui! {
                <fieldset class="flex flex-col gap-1.5 m-0 p-0 border-0">
                    <legend class="text-sm font-semibold mb-1">{text(&q["text"])}</legend>
                    {options}
                    {free}
                </fieldset>
            }
        })
        .collect_view();
    let send = {
        let (id, picks) = (id.clone(), picks.clone());
        move |_| {
            let chosen: Vec<(String, Vec<String>, String)> = picks
                .iter()
                .map(|(q, sel, other)| (q.clone(), sel.get_untracked(), other.get_untracked()))
                .collect();
            let body = match answer_body(&chosen, &note.get_untracked()) {
                Ok(b) => b,
                Err(m) => return msg.set(m.to_owned()),
            };
            msg.set(String::new());
            busy.set(true);
            let path = format!("/api/intents/{id}/answer");
            spawn(async move {
                match session.send("POST", &path, &body).await {
                    Ok(_) => reload.update(|n| *n += 1),
                    Err(e) => msg.set(e.to_string()),
                }
                busy.set(false);
            });
        }
    };
    let asking = pending.is_some();
    let open = asking || blocked;
    Effect::new(move |_| {
        if open {
            set_timeout(|| reveal("answer"), std::time::Duration::ZERO)
        }
    });
    let (title, intro, button) = if asking {
        (
            "The session needs your answers".to_owned(),
            pending
                .as_ref()
                .map(|q| text(&q["context"]))
                .unwrap_or_default(),
            "Send answers and continue",
        )
    } else {
        (
            "Reply to the session".to_owned(),
            "The session stopped without reporting or asking. Read its last message in the Runner log, then tell the next session what to do; sending queues the stage again.".to_owned(),
            "Send reply and continue",
        )
    };
    let note_label = if asking {
        "Note for the session · optional"
    } else {
        "Reply"
    };
    let button_class = if asking && leads(&s, "waiting_answers") {
        "btn btn-primary"
    } else {
        "btn"
    };
    let form = open.then(|| {
        ui! {
            <div class="p-4 flex flex-col gap-4">
                {(!intro.is_empty()).then(|| ui! { <p class="m-0 text-sm whitespace-pre-wrap">{intro.clone()}</p> })}
                {fields}
                <MarkdownEditor label=note_label value=note id="answer-note" rows=3 max_length=8000/>
                <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            </div>
            <div class="card-ft">
                <span class="text-xs text-muted mr-auto self-center">"Saved to answers.md; the next session reads it."</span>
                <button type="button" class=button_class disabled=move || busy.get() on:click=send>{button}</button>
            </div>
        }
    });
    // One `## <stage> · <time>` heading per answer in answers.md.
    let count = history
        .as_deref()
        .map_or(0, |h| h.lines().filter(|l| l.starts_with("## ")).count());
    let past = history.map(|h| {
        ui! {
            <details class="px-4 pb-3">
                <summary class="text-sm text-muted cursor-pointer py-2">"Answers given so far"</summary>
                <div class="flex flex-col gap-2">
                    <div class="flex"><ViewToggle/></div>
                    <DocBody text=h markdown=true/>
                </div>
            </details>
        }
    });
    let class = if open {
        "card approve p-0 flex flex-col min-w-0"
    } else {
        "card p-0 flex flex-col min-w-0"
    };
    ui! {
        <section id="answer" class=class>
            <div class="card-hd">
                <h2 class="card-title m-0">{if open { title } else { "Answers".to_owned() }}</h2>
                {(count > 0).then(|| ui! { <span class="badge plain">{count}</span> })}
            </div>
            {form}
            {past}
        </section>
    }
    .into_any()
}

/// Send the intent back to an earlier stage when no decision card is there to do it: a delegated
/// or unfinished stage, a session's questions, a blocked run. Unfolded when `open`; a running
/// session must be paused first. Nothing at Plan or when the intent is finished. It has the
/// status panel's primary action when Build needs other repos, and when CI failed.
#[component]
pub fn BackPanel(s: Value, reload: RwSignal<u32>, open: bool) -> impl IntoView {
    let session = use_session();
    let (id, stage) = (text(&s["id"]), text(&s["stage"]));
    let earlier = earlier_stages(&stage);
    let first = *earlier.first()?;
    if finished(&s) {
        return None;
    }
    let kind = situation(&s).map_or("", |k| k.kind);
    let (repos_change, ci_failed) = (kind == "repos_change", kind == "ci_failed");
    let open = open || repos_change || ci_failed;
    let class = if repos_change {
        "btn btn-primary"
    } else {
        "btn"
    };
    let to = RwSignal::new(first.to_owned());
    let reason = RwSignal::new(String::new());
    let msg = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let running = s["runner"]["state"] == "running";
    let hint = if running {
        "A session is running. Pause it first."
    } else if pending_questions(&s).is_some() {
        "Use this instead of answering: the questions above are closed and the chosen stage runs again with your reason."
    } else if s["runner"]["state"] == "paused" {
        "The chosen stage and every stage after it run again with your reason, once you press Resume."
    } else {
        "The chosen stage and every stage after it run again with your reason."
    };
    let options = earlier
        .into_iter()
        .map(|v| ui! { <option value=v selected=move || to.get() == v>{v}</option> })
        .collect_view();
    let fill = ci_failed.then(|| {
        let path = format!("/api/intents/{id}/ci-failure");
        let fill = move |_| {
            fill_ci_note(session, path.clone(), reason, to, msg, "back-reason");
        };
        ui! { <div><button type="button" class="btn btn-primary" on:click=fill>"Back to Build with the CI failure"</button></div> }
    });
    let send = move |_| {
        let why = reason.get_untracked().trim().to_owned();
        if why.is_empty() {
            msg.set(REASON_REQUIRED_BACK.to_owned());
            return focus("back-reason");
        }
        msg.set(String::new());
        busy.set(true);
        let path = format!("/api/intents/{id}/back");
        let body = json!({"from": stage, "to": to.get_untracked(), "reason": why});
        spawn(async move {
            match session.send("POST", &path, &body).await {
                Ok(_) => reload.update(|n| *n += 1),
                Err(e) => msg.set(e.to_string()),
            }
            busy.set(false);
        });
    };
    Some(
        ui! {
        <details id="go-back" class="card p-0 min-w-0" open=open>
            <summary class="px-4 py-3 font-semibold cursor-pointer">"Go back to an earlier stage"</summary>
            <div class="px-4 pb-4 flex flex-col gap-3">
                <p class="m-0 text-sm text-muted">{hint}</p>
                {fill}
                <MarkdownEditor label="What should change" value=reason id="back-reason" rows=2 max_length=2000 placeholder="Required: the stage's agent reads this"/>
                <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
                <div class="flex flex-wrap items-center justify-end gap-2">
                    <label class="text-sm text-muted" for="back-to">"Back to"</label>
                    <select id="back-to" class="text-sm" disabled=running on:change=move |ev| to.set(event_target_value(&ev))>{options}</select>
                    <button type="button" class=class disabled=move || running || busy.get() on:click=send>{move || format!("Go back to {}", capitalised(&to.get()))}</button>
                </div>
            </div>
        </details>
    }
    .into_any(),
    )
}

/// Puts the CI failure into `reason` and points "Back to" at Build; the person reads it and sends it.
fn fill_ci_note(
    session: Session,
    path: String,
    reason: RwSignal<String>,
    to: RwSignal<String>,
    msg: RwSignal<String>,
    field: &'static str,
) {
    spawn(async move {
        match session.get(&path).await {
            Ok(v) => match v["note"].as_str() {
                Some(note) => {
                    reason.set(note.to_owned());
                    to.set("build".into());
                    msg.set(
                        "The CI failure is in the reason. Edit it if needed, then press Go back."
                            .into(),
                    );
                    focus(field);
                }
                None => msg.set("CI is not failing any more; reload to see it.".into()),
            },
            Err(e) => msg.set(e.to_string()),
        }
    });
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

/// Work in progress (Operations band, under the repos): commit and push the intent's worktrees, open draft PRs, close it, or
/// all three at once. A running session is paused first. The result lists each repo.
#[component]
fn WipPanel(s: Value, reload: RwSignal<u32>) -> impl IntoView {
    let session = use_session();
    let id = text(&s["id"]);
    if finished(&s) {
        return ().into_any();
    }
    let close_ask = close_question(&id, &s["repos"]);
    let has_repos = !rows_of(&s["repos"]).is_empty();
    let message = RwSignal::new(String::new());
    let reason = RwSignal::new(String::new());
    let msg = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let result = RwSignal::new(Vec::<String>::new());
    let act = move |verb: &'static str| {
        let id = id.clone();
        let reason_text = reason.get_untracked().trim().to_owned();
        if matches!(verb, "close" | "ship") && reason_text.is_empty() {
            return msg.set("Write why you close it first.".to_owned());
        }
        let ask = match verb {
            "commit" => format!("Commit and push aidlc/{id} in every repo? A running session is paused first."),
            "pr" => format!("Commit, push and open a draft PR per repo for {id}? A running session is paused first."),
            "ship" => format!("Commit, push, open draft PRs, then close {id}? This cannot be undone."),
            _ => close_ask.clone(),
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
        msg.set(String::new());
        result.set(Vec::new());
        busy.set(true);
        let path = format!("/api/intents/{id}/{verb}");
        spawn(async move {
            match session.send("POST", &path, &body).await {
                Ok(v) => {
                    result.set(wip_lines(&v));
                    if let Some(e) = v["error"].as_str() {
                        msg.set(e.to_owned());
                    }
                    reload.update(|n| *n += 1);
                }
                Err(e) => msg.set(e.to_string()),
            }
            busy.set(false);
        });
    };
    let (a1, a2, a3, a4) = (act.clone(), act.clone(), act.clone(), act);
    let git = has_repos.then(|| {
        ui! {
            <Field label="Commit message · optional"><input type="text" maxlength="200" placeholder="WIP: <title> (<id>, stage <stage>)" bind:value=message/></Field>
            <div class="flex flex-wrap gap-2">
                <button type="button" class="btn btn-sm" disabled=move || busy.get() on:click=move |_| a1("commit")>"Commit & push"</button>
                <button type="button" id="open-pr" class="btn btn-sm" disabled=move || busy.get() on:click=move |_| a2("pr")>"Open draft PR"</button>
            </div>
        }
    });
    let note = (!has_repos)
        .then(|| ui! { <p class="m-0 label">"Commit and PRs need the repos Design freezes."</p> });
    let ship = has_repos.then(|| ui! {
        <button type="button" class="btn btn-sm" disabled=move || busy.get() on:click=move |_| a3("ship")>"Ship WIP & close"</button>
    });
    ui! {
        <section id="wip" tabindex="-1" class="card p-4 flex flex-col gap-3 min-w-0" aria-label="Work in progress">
            <h2 class="card-title m-0">"Work in progress"</h2>
            {git}
            {note}
            <div class="pt-3 border-t border-border">
                <Field label="Reason to close"><input type="text" maxlength="2000" placeholder="Why it stops here" bind:value=reason/></Field>
            </div>
            <div class="flex flex-wrap gap-2">
                {ship}
                <button type="button" class="btn btn-sm btn-danger" disabled=move || busy.get() on:click=move |_| a4("close")>"Close"</button>
            </div>
            <ul class="m-0 pl-4 text-sm flex flex-col gap-1">{move || result.get().into_iter().map(|l| ui! { <li class="break-words">{l}</li> }).collect_view()}</ul>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
        </section>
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
fn ModelPicker(
    id: String,
    current: String,
    reload: RwSignal<u32>,
    msg: RwSignal<String>,
) -> impl IntoView {
    let session = use_session();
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
        let path = format!("/api/intents/{id}/model");
        spawn(async move {
            match session.send("PUT", &path, &json!({ "model": model })).await {
                Ok(_) => reload.update(|n| *n += 1),
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    ui! {
        <div class="flex flex-col gap-1">
            <label class="flex items-center gap-2 text-sm">
                <span class="text-muted">"Model for next run"</span>
                <select aria-describedby="model-note" on:change=move |ev| put(event_target_value(&ev))>{options}</select>
            </label>
            <p id="model-note" class="m-0 text-xs text-muted">"Runs the intent's session from the next stage or retry; stage agents keep their configured models. A running session keeps its model."</p>
        </div>
    }
}

/// How often the live panel polls the log while the run is queued or running.
const LIVE_POLL: std::time::Duration = std::time::Duration::from_millis(1500);

/// The run log, live: polled while the run is queued or running (the last run's log otherwise),
/// following the end until the reader scrolls up. `tail` (the intent view's `log_tail`) shows
/// until the first poll answers. A state change reloads the intent.
#[component]
fn LivePanel(id: String, state: String, tail: String, reload: RwSignal<u32>) -> impl IntoView {
    let session = use_session();
    let live = RwSignal::new(LiveLog {
        text: tail,
        ..LiveLog::default()
    });
    let follow = RwSignal::new(true);
    let busy = StoredValue::new(false);
    let pre = NodeRef::<leptos::html::Pre>::new();
    let active = matches!(state.as_str(), "queued" | "running");
    let poll = move || {
        if busy.get_value() {
            return;
        }
        busy.set_value(true);
        let (id, state) = (id.clone(), state.clone());
        spawn(async move {
            let path = format!(
                "/api/intents/{id}/log{}",
                live.with_untracked(LiveLog::query)
            );
            if let Ok(a) = session.get(&path).await {
                live.update(|l| *l = l.merge(&a));
                if active && a["state"].as_str() != Some(state.as_str()) {
                    reload.update(|n| *n += 1);
                }
            }
            busy.set_value(false);
        });
    };
    let first = poll.clone();
    Effect::new(move |_| first());
    if active {
        Effect::new(move |_| {
            let poll = poll.clone();
            if let Ok(h) = set_interval_with_handle(poll, LIVE_POLL) {
                on_cleanup(move || h.clear());
            }
        });
    }
    // After each update: back to the end while following.
    Effect::new(move |_| {
        live.track();
        if follow.get_untracked() {
            if let Some(el) = pre.get_untracked() {
                el.set_scroll_top(el.scroll_height());
            }
        }
    });
    let on_scroll = move |_| {
        if let Some(el) = pre.get_untracked() {
            follow.set(el.scroll_height() - el.scroll_top() - el.client_height() < 8);
        }
    };
    let jump = move |_| {
        follow.set(true);
        if let Some(el) = pre.get_untracked() {
            el.set_scroll_top(el.scroll_height());
        }
    };
    let title = if active { "Live" } else { "Last run log" };
    let copy = move |_| live.with_untracked(|l| copy_text(&l.text));
    ui! {
        <div id="live-log" tabindex="-1" class="term flex-1" class:on=active>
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

/// Failed (red) or pending (amber) CI checks of one repo as chips, linked when the check has a URL.
fn check_chips(r: &Value, key: &str) -> AnyView {
    let class = if key == "failed" {
        "chip err"
    } else {
        "chip warn"
    };
    ci_checks(&Value::Array(vec![r.clone()]), key)
        .into_iter()
        .map(|(_, name, url)| match url {
            Some(u) => {
                ui! { <a class=class href=u target="_blank" rel="noopener noreferrer">{name}</a> }
                    .into_any()
            }
            None => ui! { <span class=class>{name}</span> }.into_any(),
        })
        .collect_view()
        .into_any()
}

/// Affected repos (Operations band): chosen at Design, frozen when Design is approved. One card per
/// repo in deploy order: name, branch and base; the PR pill and CI badge; failing and pending
/// checks; the why, two lines with the full text behind "Files & why". The header rolls up the
/// repos, the open PRs and the worst CI.
#[component]
fn AffectedRepos(repos: Vec<Value>) -> impl IntoView {
    if repos.is_empty() {
        return ui! { <Card title="Affected repos"><p class="m-0 label">"Affected repos: chosen at Design"</p></Card> }.into_any();
    }
    let open = repos.iter().filter(|r| r["pr"]["state"] == "open").count();
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let rollup = format!(
        "{} · {} open",
        plural(repos.len(), "repo", "repos"),
        plural(open, "PR", "PRs")
    );
    let ci = match ci_rollup(&Value::Array(repos.clone())) {
        "none" => None,
        state => Some(ui! { <Badge state=state.to_owned()/> }),
    };
    let rows = repos
        .iter()
        .map(|r| {
            let why = text(&r["why"]);
            let base = r["base"].as_str().map(|b| {
                let label = format!("base {}", short(Some(b)));
                ui! { <span class="text-xs text-subtle font-mono" title=b.to_owned()>{label}</span> }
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
        <section class="card p-0 flex flex-col min-w-0" aria-label="Affected repos">
            <div class="card-hd">
                <h2 class="card-title m-0">"Affected repos"</h2>
                <span class="flex-1"></span>
                <span class="text-xs text-muted">{rollup}</span>
                {ci}
            </div>
            <ol class="list-none m-0 p-3 flex flex-col gap-2">{rows}</ol>
        </section>
    }
    .into_any()
}

/// A PR merged while its CI fails: the default branch may be broken. Offers a follow-up intent in
/// the same task, seeded with the CI failure (`ci-failure.md`, read by Plan). `lead`: its button
/// is the status panel's primary one.
#[component]
pub fn FollowUpPanel(s: Value, #[prop(optional)] lead: bool) -> impl IntoView {
    let broken = merged_failing(&s["repos"]);
    let stage = text(&s["stage"]);
    if broken.is_empty() || !matches!(stage.as_str(), "deploy" | "maintain" | "done" | "closed") {
        return ().into_any();
    }
    let session = use_session();
    let id = text(&s["id"]);
    let msg = RwSignal::new(String::new());
    let created = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let checks = ci_checks(&Value::Array(broken.clone()), "failed")
        .into_iter()
        .map(|(repo, name, url)| {
            let label = format!("{repo}: {name}");
            match url {
                Some(u) => {
                    ui! { <li><a href=u target="_blank" rel="noopener noreferrer">{label}</a></li> }
                        .into_any()
                }
                None => ui! { <li>{label}</li> }.into_any(),
            }
        })
        .collect_view();
    let prs = broken
        .iter()
        .map(|r| format!("{} #{}", text(&r["name"]), text(&r["pr"]["number"])))
        .collect::<Vec<_>>()
        .join(", ");
    let in_task = s["task"].is_string();
    let start = {
        let id = id.clone();
        move |_| {
            if busy.get_untracked() {
                return;
            }
            busy.set(true);
            msg.set(String::new());
            let path = format!("/api/intents/{id}/followup");
            spawn(async move {
                match session.send("POST", &path, &json!({})).await {
                    Ok(v) => created.set(v["id"].as_str().map(str::to_owned)),
                    Err(e) => msg.set(e.to_string()),
                }
                busy.set(false);
            });
        }
    };
    let class = if lead {
        "btn btn-primary"
    } else {
        "btn btn-sm"
    };
    let action = if in_task {
        ui! {
            <div class="flex flex-wrap items-center gap-2">
                <button type="button" class=class disabled=move || busy.get() || created.get().is_some() on:click=start>"Start follow-up intent"</button>
                {move || created.get().map(|c| {
                    let href = format!("/board/intent/{c}");
                    ui! { <span class="text-sm">"Started "<NavLink href>{c}</NavLink></span> }
                })}
                <span class="text-sm err" role="alert">{move || msg.get()}</span>
            </div>
        }
        .into_any()
    } else {
        let cmd = format!("dtech-aidlc start --parent {id} \"Fix CI failure after {id}\"");
        let copy = cmd.clone();
        ui! {
            <p class="m-0 text-sm">"Start a follow-up: "<code class="select-all break-words">{cmd}</code></p>
            <div><button type="button" class=class on:click=move |_| copy_text(&copy)>"Copy command"</button></div>
        }
        .into_any()
    };
    ui! {
        <section role="alert" class="card callout err p-4 flex flex-col gap-2">
            <b>{format!("Merged while CI fails: {prs}")}</b>
            <ul class="m-0 pl-5 text-sm">{checks}</ul>
            <span class="text-sm">"The default branch may be broken. A follow-up intent in the same task gets the CI failure as input for Plan."</span>
            {action}
        </section>
    }
    .into_any()
}

/// How often a deploy gate whose CI still runs reloads the intent (while no reason is typed).
const CI_POLL: std::time::Duration = std::time::Duration::from_secs(30);

/// The CI of a deploy gate, above its reason: failing checks with links and a way to send the
/// deploy back to Build with the failure, running checks, or a pass; and the release decision.
/// `fill` loads the CI failure note into the reason and points "Back to" at Build.
fn ci_callout(intent: &Value, fill: impl Fn() + Clone + Send + Sync + 'static) -> AnyView {
    let repos = &intent["repos"];
    let list = |key: &str| {
        ci_checks(repos, key)
            .into_iter()
            .map(|(repo, name, url)| {
                let label = format!("{repo}: {name}");
                match url {
                    Some(u) => ui! { <li><a href=u target="_blank" rel="noopener noreferrer">{label}</a></li> }.into_any(),
                    None => ui! { <li>{label}</li> }.into_any(),
                }
            })
            .collect_view()
    };
    let release = intent["release_decision"].as_str().map(|d| {
        let class = match d {
            "ready" => "badge ok",
            "ready-with-risks" => "badge warn",
            _ => "badge err",
        };
        ui! { <span class="text-sm">"Release decision "<span class=class>{d.to_owned()}</span></span> }
    });
    let class = if leads(intent, "ci_failed") {
        "btn btn-sm btn-primary"
    } else {
        "btn btn-sm"
    };
    // A merged branch is finished: a follow-up intent fixes it, not a return to Build.
    let back = merged_failing(repos).is_empty().then(|| {
        ui! {
            <span class="text-sm">"Send it back to Build with the failure as the note: the builder fixes it, and Test and Deploy run again."</span>
            <div><button type="button" class=class on:click=move |_| fill()>"Back to Build with the CI failure"</button></div>
        }
    });
    let ci = match ci_rollup(repos) {
        "fail" => ui! {
            <div role="alert" class="callout err flex flex-col gap-2">
                <b>"CI failed on the PR."</b>
                <ul class="m-0 pl-5 text-sm">{list("failed")}</ul>
                <span class="text-sm">"Approving now ships a failing build."</span>
                {back}
            </div>
        }
        .into_any(),
        "pending" => ui! {
            <div class="callout warn flex flex-col gap-1">
                <b>"CI is still running."</b>
                <ul class="m-0 pl-5 text-sm">{list("pending")}</ul>
                <span class="text-sm">"This card refreshes every 30 s while the reason is empty. Approving before CI finishes is an override."</span>
            </div>
        }
        .into_any(),
        "pass" => ui! { <div class="callout info text-sm">"CI passed on every PR."</div> }.into_any(),
        _ => ().into_any(),
    };
    ui! { <div class="flex flex-col gap-2">{release}{ci}</div> }.into_any()
}

/// The decision card (`#decision`) of a ready stage with policy human. The buttons and the `A` key
/// share one `decide`, which posts the revision this page showed; a newer revision is refused
/// (`stale_revision`), which locks the card until the reviewer reloads. At Deploy, `intent` gives
/// the PRs' CI and the release decision: approving over a failing or running CI, or a `not-ready`
/// decision, is "Approve anyway" and needs a reason. "Go back" sends the intent to an earlier stage.
#[component]
pub fn GatePanel(
    id: String,
    row: Value,
    reload: RwSignal<u32>,
    #[prop(optional)] intent: Value,
) -> impl IntoView {
    let session = use_session();
    let reason = RwSignal::new(String::new());
    let msg = RwSignal::new(String::new());
    let stale = RwSignal::new(false);
    let stage = text(&row["stage"]);
    let deploy = stage == "deploy";
    let risks: Vec<&'static str> = if deploy {
        deploy_risks(&intent)
    } else {
        Vec::new()
    };
    let earlier = earlier_stages(&stage);
    let back_to = RwSignal::new(
        if deploy {
            Some("build")
        } else {
            earlier.first().copied()
        }
        .unwrap_or("")
        .to_owned(),
    );
    let revision = row["revision"].as_str().map(str::to_owned);
    let ok = revision.is_some();
    let rev = short(revision.as_deref());
    let path = format!("/api/intents/{id}/gate");
    let post = {
        let path = path.clone();
        move |body: Value| {
            msg.set(String::new());
            let path = path.clone();
            spawn(async move {
                match session.send("POST", &path, &body).await {
                    Ok(_) => reload.update(|n| *n += 1),
                    Err(ApiError::Status(409, b)) if b["error"] == "stale_revision" => {
                        stale.set(true)
                    }
                    Err(e) => msg.set(e.to_string()),
                }
            });
        }
    };
    let go_back = {
        let (stage, revision, post) = (stage.clone(), revision.clone(), post.clone());
        move || {
            if !ok || stale.get_untracked() {
                return;
            }
            match back_body(
                &stage,
                revision.as_deref(),
                &back_to.get_untracked(),
                &reason.get_untracked(),
            ) {
                Ok(body) => post(body),
                Err(m) => msg.set(m.to_owned()),
            }
        }
    };
    let fill_ci = {
        let path = format!("/api/intents/{id}/ci-failure");
        move || fill_ci_note(session, path.clone(), reason, back_to, msg, "gate-reason")
    };
    let decide = {
        let (stage, revision, risks) = (stage.clone(), revision.clone(), risks.clone());
        move |decision: Decision| {
            if !ok || stale.get_untracked() {
                return;
            }
            let reason = reason.get_untracked();
            let body = match decision {
                Decision::Approve => approve_body(&stage, revision.as_deref(), &reason, &risks),
                _ => gate_body(&stage, decision, revision.as_deref(), &reason),
            };
            let body = match body {
                Ok(body) => body,
                Err(m) => return msg.set(m.to_owned()),
            };
            post(body);
        }
    };
    // While a deploy's CI runs, reload now and then, unless the reviewer is typing a reason.
    if deploy && ci_rollup(&intent["repos"]) == "pending" {
        Effect::new(move |_| {
            let tick = move || {
                if reason.get_untracked().trim().is_empty() {
                    reload.update(|n| *n += 1);
                }
            };
            if let Ok(h) = set_interval_with_handle(tick, CI_POLL) {
                on_cleanup(move || h.clear());
            }
        });
    }
    #[cfg(feature = "hydrate")]
    {
        use super::palette::{
            in_editable, modal_open, shortcut, KeyPress, Overlay, OverlaySignal, Shortcut,
        };
        let decide = decide.clone();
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
            match shortcut(
                &press,
                in_editable(&ev),
                overlays
                    .and_then(|o| o.0.get_untracked())
                    .or_else(|| modal_open().then_some(Overlay::Dialog)),
            ) {
                Some(Shortcut::Approve) => {
                    ev.prevent_default();
                    decide(Decision::Approve);
                }
                Some(Shortcut::FocusReason) => {
                    ev.prevent_default();
                    focus("gate-reason");
                }
                _ => {}
            }
        });
        on_cleanup(move || handle.remove());
    }
    // After hydration and the route render, as SettingsView reads its deep link.
    Effect::new(move |_| set_timeout(|| reveal("decision"), std::time::Duration::ZERO));
    let reject = decide.clone();
    let disabled = move || !ok || stale.get();
    let title = format!("{} gate is waiting for you", capitalised(&stage));
    let file = file_name(row["artifact"].as_str().unwrap_or("")).to_owned();
    let policy = if row["policy"] == "delegated" {
        "delegated, handed to you: the loop's review made no decision"
    } else {
        "human"
    };
    let bound = if ok {
        ui! {
            <p class="m-0 text-sm text-muted">"Gate policy "<b>{policy}</b>". Your decision is bound to revision "<span class="font-mono">{rev.clone()}</span>" of "<span class="font-mono">{file}</span>". If the artifact changes before you submit, the decision is refused and you are asked to reload."</p>
        }
        .into_any()
    } else {
        ui! { <p class="m-0 text-sm text-muted">"Gate policy "<b>{policy}</b>". No reported revision yet."</p> }.into_any()
    };
    let overriding = !risks.is_empty();
    let approve_label = match (ok, overriding) {
        (true, false) => format!("Approve {rev}"),
        (true, true) => format!("Approve {rev} anyway"),
        (false, _) => "Approve".to_owned(),
    };
    // One primary button per page: the approval only when nothing more pressing leads it.
    let approve_leads = situation(&intent).map_or(!overriding, |s| s.kind == "waiting_approval");
    let approve_class = if approve_leads {
        "btn btn-primary"
    } else {
        "btn"
    };
    let uncommitted = matches!(stage.as_str(), "build" | "test" | "deploy")
        .then(|| uncommitted_repos(&intent["repos"]))
        .flatten()
        .map(|list| {
            ui! { <p class="m-0 text-sm warn">{format!("{list}. Approving is refused until they are committed or removed.")}</p> }
        });
    let override_note = overriding.then(|| {
        let text = format!(
            "Approving overrides: {}. A reason is required and recorded with the decision.",
            risks.join(", ")
        );
        ui! { <p class="m-0 text-sm warn">{text}</p> }
    });
    let ci = deploy.then(|| ci_callout(&intent, fill_ci.clone()));
    let back = (!earlier.is_empty()).then(|| {
        let options = earlier
            .iter()
            .map(|s| {
                let (v, label) = (s.to_string(), s.to_string());
                let selected = move || back_to.get() == v;
                ui! { <option value=label.clone() selected=selected>{label.clone()}</option> }
            })
            .collect_view();
        let go_back = go_back.clone();
        ui! {
            <span class="inline-flex items-center gap-1">
                <label class="text-sm text-muted" for="gate-back-to">"Back to"</label>
                <select id="gate-back-to" class="text-sm" disabled=disabled on:change=move |ev| back_to.set(event_target_value(&ev))>{options}</select>
                <button type="button" class="btn" disabled=disabled on:click=move |_| go_back()>"Go back"</button>
            </span>
        }
    });
    let chip = ok.then(|| {
        let label = format!("rev {rev}");
        ui! { <span class="chip" title=revision.clone().unwrap_or_default()>{label}</span> }
    });
    let stale_callout = move || {
        stale.get().then(|| ui! {
            <div role="alert" class="callout err flex flex-wrap items-center gap-2">
                <span class="flex-1">"The artifact changed since this page loaded. Your decision was not recorded."</span>
                <button type="button" class="btn" on:click=move |_| reload.update(|n| *n += 1)>"Reload to review"</button>
            </div>
        })
    };
    let placeholder = if overriding {
        "Required: why approve over the risks above; also required to reject or go back"
    } else {
        "Optional to approve, required to reject or go back"
    };
    let body = ui! {
        <div class="p-4 flex flex-col gap-3">
            {bound}
            {ci}
            {override_note}
            {uncommitted}
            <MarkdownEditor label="Reason" value=reason id="gate-reason" rows=3 max_length=2000 placeholder=placeholder/>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            {stale_callout}
        </div>
    }
    .into_any();
    let footer = ui! {
        <div class="card-ft">
            <span class="text-xs text-muted mr-auto self-center"><span class="kbd">"A"</span>" approve · "<span class="kbd">"R"</span>" reject (outside the editor)"</span>
            {back}
            <button type="button" class="btn btn-danger" disabled=disabled on:click=move |_| reject(Decision::Reject)>"Reject"</button>
            <button type="button" class=approve_class disabled=disabled on:click=move |_| decide(Decision::Approve)>{approve_label}</button>
        </div>
    }
    .into_any();
    ui! {
        <section id="decision" class="card approve p-0 flex flex-col min-w-0">
            <div class="card-hd">
                <h2 class="card-title m-0">{title}</h2>
                <span class="flex-1"></span>
                {chip}
            </div>
            {body}
            {footer}
        </section>
    }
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
            <Card title="Events"><Suspense>{body}</Suspense></Card>
        </div>
    }
}

/// The Events table: one page of `events` (newest first), and the pager when there is more than one.
#[component]
fn EventsTable(events: Vec<Value>, page: RwSignal<usize>) -> impl IntoView {
    let wrap = NodeRef::<leptos::html::Div>::new();
    let total = events.len();
    let window = move || page_window(total, page.get(), EVENTS_PAGE_SIZE);
    let rows = move || {
        let w = window();
        events[w.start..w.end]
            .iter()
            .map(|e| {
                let cells = [local(e["ts"].as_str().unwrap_or("")), text(&e["event"]), text(&e["stage"]), text(&e["agent"]), text(&e["model"]), via_label(&e["via"]), text(&e["outcome"])];
                let ms = e["ms"].as_f64().map(dur).unwrap_or_default();
                ui! { <tr class:has-error={e["outcome"] == "error"}>{cells.map(|c| ui! { <td>{c}</td> })}<td class="num">{ms}</td></tr> }
            })
            .collect_view()
    };
    let pager = move || {
        let w = window();
        (w.pages > 1).then(|| ui! { <EventsPager window=w total page wrap/> })
    };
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

/// Previous / Next and where the page sits; a page change scrolls the table back to the top.
#[component]
fn EventsPager(
    window: PageWindow,
    total: usize,
    page: RwSignal<usize>,
    wrap: NodeRef<leptos::html::Div>,
) -> impl IntoView {
    let scroll_top = move || {
        if let Some(el) = wrap.get_untracked() {
            el.set_scroll_top(0);
        }
    };
    let previous = move |_: leptos::ev::MouseEvent| {
        page.update(|p| *p = p.saturating_sub(1));
        scroll_top();
    };
    let next = move |_: leptos::ev::MouseEvent| {
        page.update(|p| *p += 1);
        scroll_top();
    };
    let status = format!(
        "Showing {}–{} of {} · Page {} of {}",
        window.start + 1,
        window.end,
        total,
        window.page + 1,
        window.pages
    );
    let (first, last) = (window.page == 0, window.page + 1 >= window.pages);
    ui! {
        <nav aria-label="Events pages" class="flex items-center gap-3 flex-wrap">
            <span aria-live="polite">{status}</span>
            <button type="button" class="btn" disabled=first on:click=previous>"Previous"</button>
            <button type="button" class="btn" disabled=last on:click=next>"Next"</button>
        </nav>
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

    fn gate_row(revision: Option<&str>) -> Value {
        json!({"stage": "deploy", "revision": revision, "status": "ready", "policy": "human",
            "artifact": ".dtech-aidlc/intents/x/review.md"})
    }

    /// The opening tags of the `<button` elements in `html`.
    fn buttons(html: &str) -> Vec<&str> {
        html.split("<button")
            .skip(1)
            .map(|b| &b[..b.find("</button>").unwrap()])
            .collect()
    }

    #[test]
    fn gate_panel_with_revision_renders_anchor_buttons_and_hint() {
        let html = render(Mode::Hub, || {
            let row = gate_row(Some("fnv1a64:a1b2c3d4e5f6"));
            ui! { <GatePanel id="I-1".to_owned() row reload=RwSignal::new(0)/> }
        });
        assert!(html.contains("id=\"decision\""), "{html}");
        assert!(html.contains("Deploy gate is waiting for you"), "{html}");
        assert!(html.contains("id=\"gate-reason\""), "{html}");
        assert!(
            html.contains(">A</span>") && html.contains(">R</span>"),
            "{html}"
        );
        assert!(html.contains("reject (outside the editor)"), "{html}");
        assert!(html.contains("review.md"), "{html}");
        let b = buttons(&html);
        let approve = b
            .iter()
            .find(|b| b.ends_with(">Approve a1b2c3d4e5"))
            .expect("approve");
        let reject = b.iter().find(|b| b.ends_with(">Reject")).expect("reject");
        assert!(
            !approve.contains("disabled") && !reject.contains("disabled"),
            "{html}"
        );
        assert!(!html.contains("No reported revision yet."), "{html}");
    }

    /// AC7: the gate reason editor answers no ex command, so no `:w` can decide a gate.
    #[test]
    fn gate_reason_editor_has_no_ex() {
        let html = render(Mode::Hub, || {
            let row = gate_row(Some("fnv1a64:a1b2c3d4e5f6"));
            ui! { <GatePanel id="I-1".to_owned() row reload=RwSignal::new(0)/> }
        });
        assert!(html.contains("data-ex=\"\""), "{html}");
        assert!(html.contains("id=\"gate-reason\""), "{html}");
    }

    /// A deploy gate whose CI fails: the failing check links, the way back to Build, "Approve
    /// anyway" (not primary) and the override note.
    #[test]
    fn gate_panel_deploy_ci_fail_offers_back_and_override() {
        let html = render(Mode::Hub, || {
            let row = gate_row(Some("fnv1a64:a1b2c3d4e5f6"));
            let intent = json!({"release_decision": "not-ready", "repos": [{"name": "my-cms", "ci": "fail",
                "pr": {"number": 82, "state": "open", "url": "/a/b/pull/82"},
                "failed": [{"name": "rust (apps/api)", "url": "/a/b/actions/runs/1/job/2"}],
                "pending": []}]});
            ui! { <GatePanel id="I-1".to_owned() row reload=RwSignal::new(0) intent/> }
        });
        assert!(html.contains("CI failed on the PR."), "{html}");
        assert!(html.contains("my-cms: rust (apps/api)"), "{html}");
        assert!(
            html.contains("href=\"/a/b/actions/runs/1/job/2\""),
            "{html}"
        );
        assert!(html.contains("not-ready"), "{html}");
        assert!(
            html.contains("Approving overrides: CI failing, release decision not-ready."),
            "{html}"
        );
        let b = buttons(&html);
        let approve = b
            .iter()
            .find(|b| b.ends_with(">Approve a1b2c3d4e5 anyway"))
            .expect("approve anyway");
        assert!(!approve.contains("btn-primary"), "{html}");
        assert!(
            b.iter()
                .any(|b| b.ends_with(">Back to Build with the CI failure")),
            "{html}"
        );
        assert!(b.iter().any(|b| b.ends_with(">Go back")), "{html}");
        assert!(html.contains("id=\"gate-back-to\""), "{html}");
        for s in ["test", "build", "design", "plan"] {
            assert!(html.contains(&format!(">{s}</option>")), "{s}: {html}");
        }
        assert!(!html.contains(">maintain</option>"), "{html}");
    }

    #[test]
    fn gate_panel_deploy_ci_pending_and_pass() {
        let gate = |ci: &str, pending: Value| {
            render(Mode::Hub, move || {
                let row = gate_row(Some("fnv1a64:a1b2c3d4e5f6"));
                let intent = json!({"release_decision": "ready", "repos": [{"name": "a", "ci": ci, "failed": [], "pending": pending.clone()}]});
                ui! { <GatePanel id="I-1".to_owned() row reload=RwSignal::new(0) intent/> }
            })
        };
        let html = gate("pending", json!([{"name": "rust", "url": null}]));
        assert!(html.contains("CI is still running."), "{html}");
        assert!(html.contains("a: rust"), "{html}");
        assert!(
            buttons(&html)
                .iter()
                .any(|b| b.ends_with(">Approve a1b2c3d4e5 anyway")),
            "{html}"
        );
        let html = gate("pass", json!([]));
        assert!(html.contains("CI passed on every PR."), "{html}");
        let b = buttons(&html);
        let approve = b
            .iter()
            .find(|b| b.ends_with(">Approve a1b2c3d4e5"))
            .expect("approve");
        assert!(approve.contains("btn-primary"), "{html}");
        assert!(!html.contains("Approving overrides"), "{html}");
    }

    #[test]
    fn follow_up_panel_after_merge_with_failing_ci_from_deploy_on() {
        let repos = json!([{"name": "my-cms", "ci": "fail", "pr": {"number": 82, "state": "merged", "url": "/a/b/pull/82"},
            "failed": [{"name": "rust (apps/api)", "url": null}], "pending": []}]);
        let html = render(Mode::Hub, {
            let repos = repos.clone();
            move || {
                let s = json!({"id": "fix-x", "stage": "maintain", "task": "t-0004", "repos": repos.clone()});
                ui! { <FollowUpPanel s/> }
            }
        });
        assert!(html.contains("Merged while CI fails: my-cms #82"), "{html}");
        assert!(html.contains("my-cms: rust (apps/api)"), "{html}");
        assert!(
            buttons(&html)
                .iter()
                .any(|b| b.ends_with(">Start follow-up intent")),
            "{html}"
        );
        let html = render(Mode::Hub, {
            let repos = repos.clone();
            move || {
                let s = json!({"id": "fix-x", "stage": "maintain", "repos": repos.clone()});
                ui! { <FollowUpPanel s/> }
            }
        });
        assert!(html.contains("dtech-aidlc start --parent fix-x"), "{html}");
        let html = render(Mode::Hub, move || {
            let s = json!({"id": "fix-x", "stage": "deploy", "task": "t", "repos": repos.clone()});
            ui! { <FollowUpPanel s/> }
        });
        assert!(html.contains("Merged while CI fails"), "{html}");
    }

    #[test]
    fn gate_panel_without_revision_disables_both_buttons() {
        let html = render(Mode::Hub, || {
            ui! { <GatePanel id="I-1".to_owned() row=gate_row(None) reload=RwSignal::new(0)/> }
        });
        let b = buttons(&html);
        let approve = b.iter().find(|b| b.ends_with(">Approve")).expect("approve");
        let reject = b.iter().find(|b| b.ends_with(">Reject")).expect("reject");
        assert!(
            approve.contains("disabled") && reject.contains("disabled"),
            "{html}"
        );
        assert!(html.contains("No reported revision yet."), "{html}");
    }

    fn runner_html(runner: Value, stage: &str) -> String {
        let s = json!({"id": "I-44", "stage": stage, "runner": runner});
        render(
            Mode::Hub,
            || ui! { <RunnerPanel s reload=RwSignal::new(0)/> },
        )
    }

    #[test]
    fn runner_not_run_shows_note() {
        let html = runner_html(Value::Null, "design");
        assert!(html.contains("Not run by the runner"), "{html}");
        assert!(html.contains(">not run</span>"), "{html}");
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
            dd[..dd.find("</dd>").unwrap()].ends_with(">claude-opus-5-5"),
            "{html}"
        );
        assert!(!html.contains("old-model"), "{html}");
        assert!(
            !html.contains("Subagent model"),
            "an old run has none: {html}"
        );
    }

    #[test]
    fn runner_shows_session_and_subagent_models() {
        let html = runner_html(
            json!({"state": "running", "stage": "design",
                "ai": {"design": {"profile": "machine", "model": "claude-sonnet-5-6", "model_source": "mapped",
                    "agent": "dtech-aidlc-loop-manager",
                    "stage_agent": {"agent": "dtech-aidlc-designer", "model": "claude-opus-5-6", "model_source": "mapped"}}}}),
            "design",
        );
        for (label, model) in [
            ("Session model (loop-manager)", "claude-sonnet-5-6"),
            ("Subagent model (designer)", "claude-opus-5-6"),
        ] {
            let at = html.find(&format!(">{label}</dt>")).expect(label);
            let dd = &html[at..];
            assert!(
                dd[..dd.find("</dd>").unwrap()].ends_with(&format!(">{model}")),
                "{html}"
            );
        }
    }

    #[test]
    fn runner_running_shows_live_log_and_next_run_model() {
        let s = json!({"id": "I-44", "stage": "build", "model": "claude-fable-5-2",
            "runner": {"state": "running", "stage": "build", "log_tail": "→ Bash: <ls>"}});
        let html = render(
            Mode::Hub,
            || ui! { <RunnerPanel s reload=RwSignal::new(0)/> },
        );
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
        let html = render(Mode::Hub, || ui! { <AffectedRepos repos=Vec::new()/> });
        assert!(html.contains("Affected repos: chosen at Design"), "{html}");
    }

    #[test]
    fn affected_repos_pr_error_is_unavailable_with_title() {
        let repos = vec![
            json!({"name": "api", "why": "tokens", "deploy_order": 1, "branch": "b",
            "pr": null, "pr_error": "gh: x", "ci": "pass"}),
        ];
        let html = render(Mode::Hub, || ui! { <AffectedRepos repos/> });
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

    /// AC6: a removed intent's page says who removed it from Monitor and when.
    #[test]
    fn intent_header_names_who_removed_it() {
        let header = |removal: Value| {
            let s = json!({"id": "a", "title": "A", "stage": "done", "removal": removal});
            board_html(move || ui! { <IntentHeader s/> })
        };
        let html = header(json!({"by": "sam", "at": "2026-12-22T08:00:41.000Z"}));
        assert!(
            html.contains("Removed from Monitor by sam on 2026-12-22. Its worktrees were deleted."),
            "{html}"
        );
        assert!(!header(Value::Null).contains("Removed from Monitor"));
    }

    #[test]
    fn intent_header_title_is_h2_with_task_repos_and_ai() {
        let s = json!({"id": "I-42", "title": "Add Apple Pay", "task": "T-12", "stage": "deploy",
            "repos": [{"name": "api"}, "web"], "repo_hints": ["ignored"],
            "runner": {"state": "awaiting_approval", "stage": "deploy",
                "ai": {"deploy": {"profile": "default", "model": "opus",
                    "stage_agent": {"agent": "dtech-aidlc-releaser", "model": "sonnet"}}}}});
        // NavLink needs a router, and the server router its request URL.
        let html = render(Mode::Hub, || {
            provide_context(leptos_router::location::RequestUrl::new(
                "/board/intent/I-42",
            ));
            ui! { <leptos_router::components::Router><IntentHeader s/></leptos_router::components::Router> }
        });
        assert!(!html.contains("<h1"), "{html}");
        let h2 = &html[html.find("<h2").expect("h2")..];
        assert!(
            h2[..h2.find("</h2>").unwrap()].ends_with(">Add Apple Pay"),
            "{html}"
        );
        for part in [
            ">I-42<",
            ">awaiting_approval<",
            ">T-12<",
            ">api<",
            ">web<",
            ">default<",
            ">opus<",
            "releaser",
            ">sonnet<",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(
            !html.contains("ignored") && !html.contains("Repo hints"),
            "{html}"
        );
    }

    /// The server render of `IntentPage` for `s` (Stages view), inside a router for `NavLink`.
    fn intent_page_html(s: Value) -> String {
        render(Mode::Hub, move || {
            provide_context(leptos_router::location::RequestUrl::new(
                "/board/intent/I-7",
            ));
            ui! {
                <leptos_router::components::Router>
                    <IntentPage s reload=RwSignal::new(0) telemetry=RwSignal::new(false)/>
                </leptos_router::components::Router>
            }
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

    /// The page's order: header, status, stage cards with the report, changes, the operations band,
    /// the audit. The PR pill and CI badge are in the repos card; the report scrolls on its own.
    #[test]
    fn intent_page_order_is_status_cards_changes_operations_audit() {
        let runner = json!({"state": "running", "stage": "build", "log_tail": "x"});
        let html = intent_page_html(page_intent(open_pr_repo(), runner));
        let order = [
            "<h2",
            "id=\"status\"",
            "role=\"tablist\"",
            "id=\"report\"",
            "id=\"changes\"",
            ">Runner<",
            ">Affected repos<",
            ">Work in progress<",
            ">Audit<",
        ]
        .map(|n| at(&html, n));
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?} {html}");
        assert!(at(&html, "</header>") < at(&html, "#42 open"), "{html}");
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
        let panel = &html[at(&html, "id=\"report\"")..];
        let tag = &panel[..panel.find('>').unwrap()];
        assert!(
            tag.contains("max-h-[70vh]") && tag.contains("overflow-auto"),
            "{tag}"
        );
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

    /// A blocked run needs a reply now: the reply panel comes before the runner. Otherwise past
    /// answers sit after the reports, folded, with their count.
    #[test]
    fn intent_page_reply_on_top_when_blocked_answers_below_otherwise() {
        let answers = "# Answers from a person\n\n## build · t1\n\nok\n\n## build · t2\n\ngo\n";
        let mut s = page_intent(
            json!([]),
            json!({"state": "blocked", "stage": "build", "reason": "x"}),
        );
        s["ask"] = json!({"answers": answers});
        let html = intent_page_html(s.clone());
        assert!(
            at(&html, "Reply to the session") < at(&html, ">Runner<"),
            "{html}"
        );

        s["runner"] = json!({"state": "running", "stage": "build"});
        let html = intent_page_html(s);
        let answers = section(&html, "id=\"answer\"");
        assert!(
            at(&html, "role=\"tablist\"") < at(&html, "id=\"answer\""),
            "{html}"
        );
        assert!(
            answers.contains("<span class=\"badge plain ui\">2</span>"),
            "{answers}"
        );
        assert!(
            answers.contains("<details class=\"px-4 pb-3 ui\">"),
            "folded: {answers}"
        );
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

    /// AC-B8 (R8; signal 8): a blocked card keeps the whole reason (not clamped) in a fold whose
    /// summary is the headline.
    #[test]
    fn need_card_blocked_long_reason_has_full_text() {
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
        let details = &html[at(&html, "<details")..];
        let details = &details[..details.find("</details>").unwrap()];
        let summary = &details[..details.find("</summary>").unwrap()];
        assert!(summary.ends_with(&headline), "{details}");
        let full = details.find(&reason).expect("full reason");
        let holder = &details[..full];
        let holder = &holder[holder.rfind('<').unwrap()..];
        assert!(!holder.contains("line-clamp-2"), "{holder}");
        assert!(details.contains("Read its last message below"), "{details}");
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
        board_html(move || ui! { <NeedsYou items msg=RwSignal::new(String::new())/> })
    }

    #[test]
    fn needs_you_strip_shows_three_then_more() {
        let five = ["a", "b", "c", "d", "e"].map(|id| need(Need::Awaiting, id));
        let html = strip(five.to_vec());
        let inbox = &html[html.find("inbox").expect("inbox")..];
        assert_eq!(inbox.matches("<article").count(), 3, "{html}");
        assert!(html.contains(">+2 more</button>"), "{html}");
        assert!(html.contains("badge warn plain"), "{html}");
        assert!(html.contains(">5<"), "{html}");

        let html = strip(five[..3].to_vec());
        assert_eq!(html.matches("<article").count(), 3, "{html}");
        assert!(!html.contains("more"), "{html}");

        assert!(!strip(Vec::new()).contains("Needs you"));
    }

    #[test]
    fn needs_you_awaiting_card_links_review_to_decision() {
        let html = strip(vec![need(Need::Awaiting, "b")]);
        assert!(html.contains("card approve"), "{html}");
        assert!(html.contains("href=\"/board/intent/b#decision\""), "{html}");
        assert!(html.contains(">Review</a>"), "{html}");
        assert!(html.contains("data-stage=\"deploy\""), "{html}");
        assert!(html.contains("t-0001 Refunds"), "{html}");
    }

    #[test]
    fn needs_you_blocked_card_has_retry_and_open() {
        let html = strip(vec![need(Need::Blocked, "a")]);
        assert!(html.contains(">blocked<"), "{html}");
        assert!(html.contains(">Retry</button>"), "{html}");
        assert!(html.contains("href=\"/board/intent/a\""), "{html}");
        assert!(html.contains(">Open</a>"), "{html}");
    }

    #[test]
    fn needs_you_input_card_links_answer_and_blocked_shows_reason() {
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
    fn ask_panel_shows_the_survey_for_pending_questions() {
        let q = json!({"questions": {"context": "No C linker here.", "answered_at": null, "questions": [
            {"id": "env", "text": "Install a toolchain?", "options": ["Yes", "No"], "multi": false, "other": false},
            {"id": "why", "text": "Anything else?", "options": [], "multi": false, "other": true}
        ]}, "answers": null});
        let s = intent_with(json!({"state": "needs_input"}), q, "test", json!([]));
        let html = board_html(move || ui! { <AskPanel s reload=RwSignal::new(0)/> });
        assert!(html.contains("The session needs your answers"), "{html}");
        assert!(html.contains("No C linker here."), "{html}");
        assert!(
            html.contains("type=\"radio\"") && html.contains("name=\"ask-env\""),
            "{html}"
        );
        assert!(
            html.contains(">Install a toolchain?<") && html.contains(">Yes<"),
            "{html}"
        );
        assert!(html.contains("placeholder=\"Your answer\""), "{html}");
        assert!(
            html.contains(">Send answers and continue</button>"),
            "{html}"
        );
    }

    #[test]
    fn ask_panel_offers_a_reply_when_blocked_and_hides_otherwise() {
        let none = json!({"questions": null, "answers": null});
        let s = intent_with(json!({"state": "blocked"}), none.clone(), "test", json!([]));
        let html = board_html(move || ui! { <AskPanel s reload=RwSignal::new(0)/> });
        assert!(
            html.contains("Reply to the session")
                && html.contains(">Send reply and continue</button>"),
            "{html}"
        );
        let s = intent_with(json!({"state": "running"}), none, "test", json!([]));
        let html = board_html(move || ui! { <AskPanel s reload=RwSignal::new(0)/> });
        assert!(!html.contains("id=\"answer\""), "{html}");
        let past = json!({"questions": null, "answers": "# Answers from a person\n\nYes"});
        let s = intent_with(json!({"state": "running"}), past, "test", json!([]));
        let html = board_html(move || ui! { <AskPanel s reload=RwSignal::new(0)/> });
        assert!(
            html.contains("Answers given so far") && html.contains(">Answers from a person<"),
            "{html}"
        );
    }

    /// A session's questions on a delegated, unfinished stage: no decision card, so "Go back" shows
    /// unfolded between the questions and the runner. Locked while running, gone at Plan.
    #[test]
    fn go_back_shows_without_a_decision_card() {
        let mut s = page_intent(
            json!([]),
            json!({"state": "needs_input", "stage": "build", "reason": "x"}),
        );
        s["stage"] = json!("build");
        s["stages"] = json!([{"stage": "build", "status": "pending", "policy": "delegated"}]);
        s["ask"] = json!({"questions": {"context": "", "answered_at": null, "questions": [
            {"id": "q1", "text": "How?", "options": ["A"], "multi": false, "other": true}]}});
        let html = intent_page_html(s.clone());
        assert!(!html.contains("id=\"decision\""), "{html}");
        let back = at(&html, "id=\"go-back\"");
        assert!(
            at(&html, "id=\"answer\"") < back && back < at(&html, ">Runner<"),
            "{html}"
        );
        let tag = |h: &str| {
            let t = &h[at(h, "id=\"go-back\"")..];
            t[..t.find('>').unwrap()].to_owned()
        };
        assert!(tag(&html).contains(" open"), "{}", tag(&html));
        assert!(html.contains("Go back to Design"), "{html}");

        s["ask"] = Value::Null;
        s["runner"]["state"] = json!("running");
        let html = intent_page_html(s.clone());
        assert!(!tag(&html).contains(" open"), "{}", tag(&html));
        assert!(html.contains("Pause it first"), "{html}");

        s["stage"] = json!("plan");
        assert!(!intent_page_html(s).contains("id=\"go-back\""));
    }

    #[test]
    fn wip_panel_needs_repos_for_git_and_hides_when_finished() {
        let none = json!({"questions": null, "answers": null});
        let repos = json!([{"name": "api", "branch": "aidlc/i-1"}]);
        let s = intent_with(Value::Null, none.clone(), "build", repos);
        let html = board_html(move || ui! { <WipPanel s reload=RwSignal::new(0)/> });
        for b in [
            ">Commit &amp; push</button>",
            ">Open draft PR</button>",
            ">Ship WIP &amp; close</button>",
            ">Close</button>",
        ] {
            assert!(html.contains(b), "{b}: {html}");
        }
        let s = intent_with(Value::Null, none.clone(), "plan", json!([]));
        let html = board_html(move || ui! { <WipPanel s reload=RwSignal::new(0)/> });
        assert!(
            !html.contains("Commit &amp; push") && html.contains(">Close</button>"),
            "{html}"
        );
        assert!(
            html.contains("Commit and PRs need the repos Design freezes."),
            "{html}"
        );
        let s = intent_with(Value::Null, none, "closed", json!([]));
        let html = board_html(move || ui! { <WipPanel s reload=RwSignal::new(0)/> });
        assert!(!html.contains("Work in progress"), "{html}");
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
    fn needs_you_ready_card_has_mark_done() {
        let html = strip(vec![need(Need::ReadyToClose, "t-0002")]);
        assert!(html.contains("badge ok"), "{html}");
        assert!(html.contains(">ready to close<"), "{html}");
        assert!(html.contains("All 2 intents done or closed"), "{html}");
        assert!(html.contains(">Mark Done</button>"), "{html}");
    }

    fn row(id: &str, stage: &str, runner: &str, repos: Value) -> Value {
        json!({"id": id, "title": id, "stage": stage, "status": "pending", "repos": repos, "runner": runner})
    }

    #[test]
    fn task_description_renders_markdown() {
        let src = "# Requirements\n\n- a\n- **b**".to_owned();
        let html = board_html(move || ui! { <TaskDescription text=src/> });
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
        assert!(source.contains(
            "copy_text(text.as_ref().and_then(|a| a[\"text\"].as_str()).unwrap_or(\"\"));"
        ));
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

    #[test]
    fn task_columns_counts_and_done_more() {
        let task = |id: &str, status: &str| {
            json!({"id": id, "title": format!("Task {id}"), "description": "", "status": status,
                "repo_hints": [], "intents": []})
        };
        let tasks = vec![
            task("t-0001", "New"),
            task("t-0002", "New"),
            task("t-0003", "Active"),
            task("t-0004", "Done"),
            task("t-0005", "Done"),
            task("t-0006", "Done"),
        ];
        let html = board_html(move || ui! { <TaskColumns tasks new_open=RwSignal::new(false)/> });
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
        assert!(html.contains("opacity-75"), "{html}");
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
    fn task_columns_empty_show_create_and_placeholders() {
        let html =
            board_html(|| ui! { <TaskColumns tasks=Vec::new() new_open=RwSignal::new(false)/> });
        for part in [
            "No tasks.",
            ">Create the first task</button>",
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

    /// AC20: the board card, the task card, the task's page and the intent's page say the same about one intent.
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
            let i = r.clone();
            let line = board_html(move || {
                let (reload, msg) = (RwSignal::new(0), RwSignal::new(String::new()));
                ui! { <IntentRow i reload msg/> }
            });
            assert!(line.contains(&label), "{}: {line}", s.kind);
            let header = board_html(move || ui! { <IntentHeader s=r/> });
            assert!(header.contains(&label), "{}: {header}", s.kind);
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
            dtech_aidlc_core::situation::attach(&mut s);
            intent_page_html(s)
        };
        let run = |state: &str| json!({"state": state, "stage": "test"});
        let common = [
            "Commit &amp; push",
            "Open draft PR",
            "Ship WIP &amp; close",
            "Close",
        ];
        for (html, actions) in [
            (
                page(Value::Null, "pending", "test"),
                vec!["Run", "Go back to "],
            ),
            (
                page(Value::Null, "ready", "test"),
                vec!["Run", "Reject", "Go back"],
            ),
            (
                page(run("queued"), "pending", "test"),
                vec!["Pause", "Follow", "Copy"],
            ),
            (
                page(run("running"), "pending", "test"),
                vec!["Pause", "Go back to "],
            ),
            (
                page(run("paused"), "pending", "test"),
                vec!["Resume", "Go back to "],
            ),
            (
                page(run("blocked"), "pending", "test"),
                vec!["Retry", "Pause", "Send reply and continue", "Go back to "],
            ),
            (
                page(run("awaiting_approval"), "ready", "deploy"),
                vec!["Approve a1b2c3d4e5", "Reject", "Go back", "Pause"],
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

    #[test]
    fn delete_question_counts_open_intents_and_says_no_pull_request() {
        let ask = |stages: &[&str]| {
            let rows: Vec<Value> = stages.iter().map(|s| json!({ "stage": s })).collect();
            delete_question(&json!({"id": "t-1", "intents_detail": rows}))
        };
        assert_eq!(
            ask(&["build", "done", "closed", "test"]),
            "Delete t-1? Its 2 open intent(s) will be closed without opening a pull request, and any running session stopped. This cannot be undone."
        );
        assert_eq!(ask(&["done"]), "Delete t-1? This cannot be undone.");
    }

    /// The decision card says before the click that open files refuse the approval.
    #[test]
    fn gate_panel_warns_about_uncommitted_files() {
        let html = render(Mode::Hub, || {
            let intent = json!({"repos": [{"name": "api", "uncommitted": 2}]});
            let row = gate_row(Some("fnv1a64:a1b2c3d4e5f6"));
            ui! { <GatePanel id="I-1".to_owned() row reload=RwSignal::new(0) intent/> }
        });
        assert!(
            html.contains("api: 2 uncommitted files. Approving is refused"),
            "{html}"
        );
    }

    /// AC29: task text, past answers and the resolved brief open in Preview, with the switch; Source
    /// shows the raw text.
    #[test]
    fn markdown_texts_have_the_switch_and_raw_source() {
        const RAW: &str = "## Goal\n\n- **one**";
        let views: [fn() -> AnyView; 3] = [
            || ui! { <TaskDescription text=RAW.to_owned()/> }.into_any(),
            || {
                let s = intent_with(
                    Value::Null,
                    json!({"questions": null, "answers": RAW}),
                    "test",
                    json!([]),
                );
                ui! { <AskPanel s reload=RwSignal::new(0)/> }.into_any()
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

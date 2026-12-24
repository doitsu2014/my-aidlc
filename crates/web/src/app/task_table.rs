//! The Board's task table: one row per task, filters over all tasks, and pages. The tasks come
//! from the list that the sidebar loads.

use super::board::type_badge;
use super::client::{focus, NavLink};
use super::format::{
    hint_options, newest_first, page_window, TaskFilter, TASKS_PAGE_SIZE, TASK_TYPES,
};
use super::settings::{rows_of, text};
use super::sidebar::Tasks;
use super::{ui, Field, Pager};
use leptos::prelude::*;
use serde_json::Value;

/// How the Board shows its tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Columns,
    Table,
}

/// What the Board shows. It outlives the page, so a person who opens a task and comes back finds
/// the same view, filters and page. A reload resets it.
#[derive(Clone, Copy)]
pub struct BoardState {
    pub view: RwSignal<Shown>,
    pub filter: RwSignal<TaskFilter>,
    /// Zero-based.
    pub page: RwSignal<usize>,
    /// The column a phone shows, by status.
    pub column: RwSignal<&'static str>,
    /// Which columns show all their cards.
    pub unfolded: RwSignal<[bool; 3]>,
    /// A message for the next time the Board opens.
    pub notice: RwSignal<String>,
}

impl BoardState {
    pub fn new() -> Self {
        BoardState {
            view: RwSignal::new(Shown::Columns),
            filter: RwSignal::new(TaskFilter::default()),
            page: RwSignal::new(0),
            column: RwSignal::new("Active"),
            unfolded: RwSignal::new([false; 3]),
            notice: RwSignal::new(String::new()),
        }
    }

    /// Changes the filters. The first page shows again.
    pub fn edit(self, change: impl FnOnce(&mut TaskFilter)) {
        self.filter.update(change);
        self.page.set(0);
    }

    /// The message, once.
    pub fn take_notice(self) -> String {
        self.notice.try_update(std::mem::take).unwrap_or_default()
    }
}

impl Default for BoardState {
    fn default() -> Self {
        BoardState::new()
    }
}

/// The options of a type filter: `all`, then each type after `prefix`.
pub fn type_options(board: BoardState, all: &'static str, prefix: &str) -> impl IntoView {
    let is = move |value: &'static str| board.filter.with(|f| f.kind == value);
    let types = TASK_TYPES.map(|(value, label, _)| {
        ui! { <option value=value prop:selected=move || is(value)>{format!("{prefix}{label}")}</option> }
    });
    ui! { <option value="" prop:selected=move || is("")>{all}</option>{types.collect_view()} }
}

/// Columns or Table.
#[component]
pub fn ViewSwitch(board: BoardState) -> impl IntoView {
    let button = move |id: &'static str, view: Shown, label: &'static str| {
        let pressed = move || (board.view.get() == view).to_string();
        ui! { <button id=id type="button" aria-pressed=pressed on:click=move |_| board.view.set(view)>{label}</button> }
    };
    ui! {
        <div class="seg" role="group" aria-label="Board view">
            {button("view-columns", Shown::Columns, "Columns")}
            {button("view-table", Shown::Table, "Table")}
        </div>
    }
}

/// The filters, one page of the tasks that match them, and the pager.
#[component]
pub fn TaskTable(board: BoardState) -> impl IntoView {
    let list = expect_context::<Tasks>().list;
    let with_tasks = move |read: &dyn Fn(&Value) -> Vec<Value>| {
        list.with(|l| match l {
            Some(Ok(v)) => read(v),
            _ => Vec::new(),
        })
    };
    let found = Memo::new(move |_| {
        board
            .filter
            .with(|f| with_tasks(&|tasks| newest_first(tasks, f)))
    });
    let window = Memo::new(move |_| {
        let total = found.with(Vec::len);
        page_window(total, board.page.get(), TASKS_PAGE_SIZE)
    });
    let is_filtered = Memo::new(move |_| !board.filter.with(TaskFilter::is_empty));
    let status = Signal::derive(move || {
        let (w, total) = (window.get(), found.with(Vec::len));
        let tasks = if total == 1 { "task" } else { "tasks" };
        let matching = match (is_filtered.get(), total) {
            (false, _) => "",
            (true, 1) => " matches",
            (true, _) => " match",
        };
        let shown = match total {
            0 => String::new(),
            _ => format!(" · Showing {}–{}", w.start + 1, w.end),
        };
        let (page, pages) = (w.page + 1, w.pages);
        format!("{total} {tasks}{matching}{shown} · Page {page} of {pages}")
    });
    let body = move || {
        let w = window.get();
        let rows = found.with(|f| f[w.start..w.end].iter().map(task_row).collect_view());
        if w.end > 0 {
            return ui! {
                <table class="stacked tight w-full border-collapse">
                    <thead><tr>{COLUMNS.map(|c| ui! { <th scope="col">{c}</th> })}</tr></thead>
                    <tbody>{rows}</tbody>
                </table>
            }
            .into_any();
        }
        let why = if is_filtered.get() && !with_tasks(&rows_of).is_empty() {
            "No task matches these filters. Change or clear them."
        } else {
            "No tasks yet. Create the first one with + New task."
        };
        ui! { <p id="table-empty" class="m-0 p-8 text-center text-muted">{why}</p> }.into_any()
    };
    ui! {
        <section id="task-table" class="card p-4 flex flex-col gap-4 min-w-0" aria-label="Tasks">
            <Filters board is_filtered/>
            {body}
            <Pager label="Task pages" window page=board.page status ids=["table-status", "page-prev", "page-next"]/>
        </section>
    }
}

const COLUMNS: [&str; 6] = ["ID", "Title", "Type", "Status", "Repo hints", "Intents"];

#[component]
fn Filters(board: BoardState, is_filtered: Memo<bool>) -> impl IntoView {
    let list = expect_context::<Tasks>().list;
    // The picked repo stays an option after its last task is gone.
    let repos = Memo::new(move |_| {
        let mut names = list.with(|l| match l {
            Some(Ok(v)) => hint_options(v),
            _ => Vec::new(),
        });
        let picked = board.filter.with(|f| f.hint.clone());
        if !picked.is_empty() && !names.contains(&picked) {
            names.push(picked);
        }
        names
    });
    let hint_is = move |name: &str| board.filter.with(|f| f.hint == name);
    let repos = move || {
        let names = repos.get().into_iter();
        names
            .map(|name| {
                let (value, shown) = (name.clone(), name.clone());
                ui! { <option value=value prop:selected=move || hint_is(&name)>{shown}</option> }
            })
            .collect_view()
    };
    let status_is = move |value: &str| board.filter.with(|f| f.status == value);
    let statuses = ["New", "Active", "Done"].map(|s| {
        ui! { <option value=s prop:selected=move || status_is(s)>{s}</option> }
    });
    let unfolded = RwSignal::new(false);
    let unfold = move || {
        let set = board.filter.with(|f| {
            [&f.status, &f.kind, &f.hint]
                .iter()
                .filter(|v| !v.is_empty())
                .count()
        });
        match set {
            0 => "Status, type and repo hint".to_owned(),
            n => format!("Status, type and repo hint ({n} set)"),
        }
    };
    let clear = move |_| {
        board.edit(|f| *f = TaskFilter::default());
        focus("filter-text");
    };
    ui! {
        <div class="filters" role="search" aria-label="Filter tasks">
            <Field label="Text (id, title, description)" grow=true>
                <input id="filter-text" type="search" prop:value=move || board.filter.with(|f| f.text.clone())
                    on:input=move |ev| board.edit(|f| f.text = event_target_value(&ev))/>
            </Field>
            <button id="filter-more" type="button" class="btn phone-only" aria-controls="filter-picks" aria-expanded=move || unfolded.get().to_string()
                on:click=move |_| unfolded.update(|u| *u = !*u)>{unfold}</button>
            <div id="filter-picks" class="picks" data-open=move || unfolded.get().then_some("")>
            <Field label="Status">
                <select id="filter-status" on:change=move |ev| board.edit(|f| f.status = event_target_value(&ev))>
                    <option value="" prop:selected=move || status_is("")>"All"</option>{statuses.collect_view()}
                </select>
            </Field>
            <Field label="Type">
                <select id="filter-type" on:change=move |ev| board.edit(|f| f.kind = event_target_value(&ev))>
                    {type_options(board, "All", "")}
                </select>
            </Field>
            <Field label="Repo hint">
                <select id="filter-hint" on:change=move |ev| board.edit(|f| f.hint = event_target_value(&ev))>
                    <option value="" prop:selected=move || hint_is("")>"All"</option>{repos}
                </select>
            </Field>
            </div>
            <button id="filter-clear" type="button" class="btn" disabled=move || !is_filtered.get() on:click=clear>"Clear filters"</button>
        </div>
    }
}

/// The badge of a task's status.
pub fn task_tone(status: &str) -> &'static str {
    match status {
        "Active" => "badge accent",
        "Done" => "badge ok",
        _ => "badge",
    }
}

fn task_row(t: &Value) -> impl IntoView {
    let none = || ui! { <span class="text-muted">"none"</span> };
    let (id, title, status) = (text(&t["id"]), text(&t["title"]), text(&t["status"]));
    let tone = task_tone(&status);
    let kind = type_badge(t);
    // On a phone only a cell whose value says nothing by itself shows its label.
    let is_vague = |empty: bool| empty.then_some("");
    let vague_kind = is_vague(kind.is_none());
    let no_kind = kind.is_none().then(none);
    let hints = rows_of(&t["repo_hints"]);
    let vague_hints = is_vague(hints.is_empty());
    let no_hints = hints.is_empty().then(none);
    let hints = hints
        .iter()
        .map(|h| ui! { <span class="chip mr-1">{text(h)}</span> })
        .collect_view();
    let [c_id, c_title, c_type, c_status, c_hints, c_intents] = COLUMNS;
    ui! {
        <tr>
            <td data-label=c_id class="font-mono text-xs">{id.clone()}</td>
            <td data-label=c_title class="full"><NavLink href=format!("/board/task/{id}")>{title}</NavLink></td>
            <td data-label=c_type data-vague=vague_kind>{kind}{no_kind}</td>
            <td data-label=c_status><span class=tone>{status}</span></td>
            <td data-label=c_hints data-vague=vague_hints>{hints}{no_hints}</td>
            <td data-label=c_intents data-vague="">{rows_of(&t["intents"]).len()}</td>
        </tr>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};
    use serde_json::json;

    /// The table over `tasks` with these filters, at a zero-based page.
    fn table(tasks: Value, filter: TaskFilter, page: usize) -> String {
        let html = render(Mode::Hub, || {
            provide_context(Tasks {
                list: RwSignal::new(Some(Ok(tasks))),
                reload: RwSignal::new(0),
            });
            let board = BoardState::new();
            board.filter.set(filter);
            board.page.set(page);
            provide_context(leptos_router::location::RequestUrl::new("/board"));
            ui! { <leptos_router::components::Router><TaskTable board/></leptos_router::components::Router> }
        });
        html.replace("<!>", "")
    }

    fn tasks(n: usize) -> Value {
        (1..=n)
            .map(|n| json!({"id": format!("t-{n:04}"), "title": format!("Task {n}"), "status": "New"}))
            .collect()
    }

    fn tag<'a>(html: &'a str, id: &str) -> &'a str {
        let at = html
            .find(&format!("id=\"{id}\""))
            .unwrap_or_else(|| panic!("{id}: {html}"));
        let start = html[..at].rfind('<').unwrap();
        &html[start..start + html[start..].find('>').unwrap()]
    }

    /// AC29
    #[test]
    fn row_shows_the_task_with_all_its_repo_hints_and_links_to_it() {
        let task = json!([{"id": "t-0007", "title": "Fix <b>it</b>", "type": "bug", "status": "Active",
            "repo_hints": ["api", "web", "docs"], "intents": ["a", "b"]}]);
        let html = table(task, TaskFilter::default(), 0);
        for part in [
            "href=\"/board/task/t-0007\"",
            "Fix &lt;b&gt;it&lt;/b&gt;",
            "Bug</span>",
            "Active</span>",
            "api</span>",
            "web</span>",
            "docs</span>",
            "1 task · Showing 1–1 · Page 1 of 1",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        for label in COLUMNS {
            assert!(html.contains(&format!("data-label=\"{label}\"")), "{label}");
        }
        let html = table(tasks(1), TaskFilter::default(), 0);
        assert_eq!(html.matches("none</span>").count(), 2, "{html}");
    }

    /// AC32
    #[test]
    fn status_and_buttons_say_where_the_page_is() {
        let at = |page| table(tasks(57), TaskFilter::default(), page);
        let (first, last) = (at(0), at(9));
        assert!(
            first.contains("57 tasks · Showing 1–25 · Page 1 of 3"),
            "{first}"
        );
        assert!(tag(&first, "page-prev").contains("disabled"));
        assert!(!tag(&first, "page-next").contains("disabled"));
        assert!(tag(&first, "filter-clear").contains("disabled"));
        assert!(
            last.contains("57 tasks · Showing 51–57 · Page 3 of 3"),
            "{last}"
        );
        assert!(tag(&last, "page-next").contains("disabled"));
        let text = TaskFilter {
            text: "task 57".into(),
            ..TaskFilter::default()
        };
        let one = table(tasks(57), text, 0);
        assert!(
            one.contains("1 task matches · Showing 1–1 · Page 1 of 1"),
            "{one}"
        );
        assert!(!tag(&one, "filter-clear").contains("disabled"));
    }

    #[test]
    fn empty_table_says_whether_filters_or_tasks_are_missing() {
        let text = TaskFilter {
            text: "nope".into(),
            ..TaskFilter::default()
        };
        let no_match = table(tasks(3), text.clone(), 0);
        assert!(
            no_match.contains("No task matches these filters."),
            "{no_match}"
        );
        assert!(
            no_match.contains("0 tasks match · Page 1 of 1"),
            "{no_match}"
        );
        for filter in [text, TaskFilter::default()] {
            let html = table(json!([]), filter, 0);
            assert!(html.contains("No tasks yet."), "{html}");
        }
    }

    #[test]
    fn filter_change_shows_the_first_page_and_a_notice_shows_once() {
        render(Mode::Hub, || {
            let board = BoardState::new();
            board.page.set(2);
            board.edit(|f| f.hint = "api".into());
            assert_eq!(board.page.get_untracked(), 0);
            board.notice.set("Deleted t-0001.".into());
            assert_eq!(board.take_notice(), "Deleted t-0001.");
            assert_eq!(board.take_notice(), "");
        });
    }
}

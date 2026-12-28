//! Delete on a task's page: what will be deleted, a second question for unsaved work, and what
//! went wrong. The hub decides every step; this dialog only shows its answer and sends back the
//! codes of what was shown.

use super::client::{focus, spawn, use_navigate_keep_hash, use_session, ApiError, Session};
use super::monitor::worktree_line;
use super::palette::next_tick;
use super::settings::{rows_of, text};
use super::task_table::BoardState;
use super::{dialog_keys, quoted, ui, Keys, Modal};
use leptos::prelude::*;
use serde_json::{json, Value};

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// The plan is being read.
    Checking,
    /// The first confirmation: the plan, and why it is shown again.
    Plan {
        plan: Value,
        changed: Option<String>,
    },
    /// The second confirmation, for unsaved work.
    Losses {
        plan: Value,
        losses_code: String,
        /// The work changed since it was confirmed.
        changed: bool,
        paused: Vec<String>,
    },
    Deleting,
    /// Something could not be deleted: the hub's answer.
    Partial(Value),
    /// It cannot be deleted now.
    Refused(String),
    /// The browser got no answer. The hub goes on with a large deletion, so this is no failure.
    NoAnswer,
    /// The task is gone: the message for the Board.
    Deleted(String),
}

/// The step after the hub answered a confirmed deletion of `id`.
fn after_deletion(id: &str, answer: Result<Value, ApiError>) -> Step {
    let body = match answer {
        Ok(v) if v["deleted"] == true => return Step::Deleted(deleted_note(id, &v)),
        Ok(v) => return Step::Partial(v),
        Err(ApiError::Network) => return Step::NoAnswer,
        Err(ApiError::Status(_, body)) if body["plan"].is_object() => body,
        Err(e) => return Step::Refused(e.to_string()),
    };
    let plan = body["plan"].clone();
    match body["losses_code"].as_str() {
        Some(code) => Step::Losses {
            plan,
            losses_code: code.to_owned(),
            changed: body["changed"] == true,
            paused: rows_of(&body["paused"]).iter().map(text).collect(),
        },
        None => Step::Plan {
            plan,
            changed: Some(text(&body["message"])),
        },
    }
}

/// The step after the hub answered with the plan of `id`. After a deletion without an answer, a
/// task that is not there any more was deleted.
fn after_plan(id: &str, answer: Result<Value, ApiError>, was_deleting: bool) -> Step {
    match answer {
        Ok(plan) => match plan["refused"]["message"].as_str() {
            Some(why) => Step::Refused(format!("{why} Nothing was deleted.")),
            None => Step::Plan {
                plan,
                changed: None,
            },
        },
        Err(ApiError::Status(404, _)) if was_deleting => Step::Deleted(format!("Deleted {id}.")),
        Err(e) => Step::Refused(e.to_string()),
    }
}

fn deleted_note(id: &str, answer: &Value) -> String {
    let intents = rows_of(&answer["intents"]);
    let has_worktrees = intents.iter().any(|i| !rows_of(&i["repos"]).is_empty());
    let and = if has_worktrees {
        " and its worktrees"
    } else {
        ""
    };
    let mut out = format!("Deleted {id}{and}.");
    for w in rows_of(&answer["warnings"]) {
        out += &format!(" Warning: {}", text(&w).replace('`', ""));
    }
    out
}

fn session_note(paused: &[String]) -> String {
    match paused {
        [] => String::new(),
        [id] => format!("The session of `{id}` was stopped and stays paused; Resume continues it."),
        ids => format!(
            "The sessions of `{}` were stopped and stay paused; Resume continues them.",
            ids.join("`, `")
        ),
    }
}

/// The deletion of the task on this page, and its dialog.
#[derive(Clone, Copy)]
pub struct Deletion {
    id: Signal<String>,
    session: Session,
    step: RwSignal<Option<Step>>,
    /// Counts the opened and closed dialogs, so a late answer never reaches another one.
    run: StoredValue<u32>,
    /// The page's status line.
    msg: RwSignal<String>,
    /// Loads the task again.
    reload: RwSignal<u32>,
}

impl Deletion {
    pub fn new(id: Signal<String>, msg: RwSignal<String>, reload: RwSignal<u32>) -> Self {
        Deletion {
            id,
            session: use_session(),
            step: RwSignal::new(None),
            run: StoredValue::new(0),
            msg,
            reload,
        }
    }

    fn next_run(self) -> u32 {
        self.run.update_value(|r| *r += 1);
        self.run.get_value()
    }

    /// Shows `step`, unless the dialog of `run` closed or the page is gone.
    fn show(self, run: u32, step: Step) {
        if self.run.try_get_value() == Some(run) {
            self.step.set(Some(step));
        }
    }

    /// Opens the dialog with a fresh plan. Deletes nothing.
    pub fn open(self) {
        self.check(false);
    }

    fn check(self, was_deleting: bool) {
        let (run, id) = (self.next_run(), self.id.get_untracked());
        self.msg.set(String::new());
        self.step.set(Some(Step::Checking));
        spawn(async move {
            let answer = self.session.get(&format!("/api/tasks/{id}/deletion")).await;
            self.show(run, after_plan(&id, answer, was_deleting));
        });
    }

    /// Deletes what the person saw: the code of the plan, and the one of the unsaved work.
    fn confirm(self, plan: &Value, losses_code: Option<String>) {
        let (run, id) = (self.run.get_value(), self.id.get_untracked());
        let mut body = json!({"plan": plan["plan"]});
        if let Some(code) = losses_code {
            body["losses"] = json!(code);
        }
        self.step.set(Some(Step::Deleting));
        spawn(async move {
            let path = format!("/api/tasks/{id}/delete");
            let answer = self.session.send("POST", &path, &body).await;
            self.show(run, after_deletion(&id, answer));
            // Sessions can be stopped and intents closed, also when the task stays.
            self.reload.try_update(|n| *n += 1);
        });
    }

    /// Closes the dialog, says that unsaved work was kept, and gives the focus back to the menu it was
    /// opened from.
    fn close(self) {
        self.next_run();
        if let Some(Step::Losses { paused, .. }) = self.step.get_untracked() {
            let note = format!("Nothing was deleted. {}", session_note(&paused));
            self.msg.set(note.replace('`', "").trim().to_owned());
        }
        self.step.set(None);
        next_tick(|| focus(TASK_MENU));
    }
}

/// The `⋯` button of the task's page, which holds Delete.
pub const TASK_MENU: &str = "task-more";

const CANCEL: &str = "task-delete-cancel";

/// The dialog. The focus starts on the button that deletes nothing and stays inside; Escape is
/// that button. Neither works while files are being deleted.
#[component]
pub fn DeleteDialog(deletion: Deletion) -> impl IntoView {
    let step = deletion.step;
    let board = use_context::<BoardState>();
    let go = StoredValue::new_local(use_navigate_keep_hash());
    Effect::new(move |_| {
        let target = match step.get() {
            None => return,
            Some(Step::Deleted(note)) => {
                if let Some(board) = board {
                    board.notice.set(note);
                }
                return go.with_value(|go| go("/board"));
            }
            Some(Step::Deleting) => "task-delete-progress",
            Some(_) => CANCEL,
        };
        next_tick(move || focus(target));
    });
    dialog_keys(
        &[
            "task-delete-ack",
            CANCEL,
            "task-delete-confirm",
            "task-delete-discard",
            "task-delete-retry",
        ],
        move || {
            step.with_untracked(|s| match s {
                None => Keys::Off,
                Some(Step::Deleting | Step::Deleted(_)) => Keys::Busy,
                Some(_) => Keys::On,
            })
        },
        move || deletion.close(),
    );
    let title = Signal::derive(move || {
        let id = deletion.id.get();
        step.with(|s| match s {
            Some(Step::Losses { .. }) => "Unsaved work will be lost".to_owned(),
            Some(Step::Partial(_)) => "Some worktrees could not be deleted".to_owned(),
            Some(Step::Refused(_)) => format!("{id} was not deleted"),
            _ => format!("Delete {id}"),
        })
    });
    let body = move || {
        match step.get() {
        None => ().into_any(),
        Some(Step::Checking) => ui! {
            <div class="modal-bd"><p class="m-0 text-sm" role="status">"Checking worktrees…"</p></div>
            <Buttons deletion cancel="Cancel"/>
        }
        .into_any(),
        Some(Step::Plan { plan, changed }) => plan_step(deletion, plan, changed),
        Some(Step::Losses {
            plan,
            losses_code,
            changed,
            paused,
        }) => losses_step(deletion, plan, losses_code, changed, &paused),
        Some(Step::Deleting | Step::Deleted(_)) => ui! {
            <div class="modal-bd">
            <p id="task-delete-progress" tabindex="-1" class="m-0 text-sm" role="status">"Checking the worktrees again, then deleting…"</p>
            <p class="m-0 text-xs text-muted">"Running sessions are stopped first. Large build folders can take a minute. The hub goes on when you leave the page."</p>
            </div>
        }
        .into_any(),
        Some(Step::Partial(answer)) => partial_step(deletion, &answer),
        Some(Step::Refused(message)) => ui! {
            <div class="modal-bd"><div id="task-delete-refused" class="callout err" role="alert"><div class="rm-text">{quoted(&message)}</div></div></div>
            <Buttons deletion cancel="Close" retry="Try again"/>
        }
        .into_any(),
        Some(Step::NoAnswer) => ui! {
            <div class="modal-bd"><div id="task-delete-no-answer" class="callout info" role="status"><div class="rm-text">"No answer from the hub. The deletion may still be running. Check again to see what is left."</div></div></div>
            <Buttons deletion cancel="Close" retry="Check again" was_deleting=true/>
        }
        .into_any(),
    }
    };
    ui! { <Modal title open=Signal::derive(move || step.with(Option::is_some))>{body}</Modal> }
}

/// The button that deletes nothing, then the one that starts again or `children`.
#[component]
fn Buttons(
    deletion: Deletion,
    cancel: &'static str,
    #[prop(optional)] retry: Option<&'static str>,
    #[prop(optional)] was_deleting: bool,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let retry = retry.map(|label| {
        ui! { <button id="task-delete-retry" type="button" class="btn" on:click=move |_| deletion.check(was_deleting)>{label}</button> }
    });
    ui! {
        <div class="modal-ft">
            <button id=CANCEL type="button" class="btn" on:click=move |_| deletion.close()>{cancel}</button>
            {retry}
            {children.map(|c| c())}
        </div>
    }
}

/// The first confirmation: what happens to each intent, and what is kept.
fn plan_step(deletion: Deletion, plan: Value, changed: Option<String>) -> AnyView {
    let intents = rows_of(&plan["intents"]);
    let has = |key: &str| intents.iter().any(|i| !rows_of(&i[key]).is_empty());
    let has_worktrees = has("worktrees") || intents.iter().any(|i| i["unfinished"] == true);
    let changed = changed.map(|why| {
        ui! { <div id="task-delete-plan-changed" class="callout err" role="alert"><div class="rm-text">{quoted(&why)}</div></div> }
    });
    let rows = intents.iter().map(planned_intent).collect_view();
    let list = (!intents.is_empty())
        .then(|| ui! { <ul id="task-delete-will" class="rm-list text-sm">{rows}</ul> });
    let hides =
        has_worktrees.then_some(" Intents whose worktrees are deleted leave the Monitor list.");
    let hint = has("losses").then(|| {
        ui! { <div id="task-delete-hint" class="callout warn">"Unsaved work was found. You are asked about it in the next step."</div> }
    });
    let some = |key: &str| plan[key].as_u64().is_some_and(|n| n > 0);
    let images = (some("images") || some("transcripts")).then(|| {
        ui! { <p id="task-delete-images" class="m-0 text-sm">"Its images are deleted too, with the Claude Code transcripts of the sessions that could read them. What the AI provider has cannot be deleted here."</p> }
    });
    ui! {
        <div class="modal-bd">
        {changed}
        <p class="m-0 text-sm"><strong>{text(&plan["title"])}</strong>". This cannot be undone."{(!has_worktrees).then_some(" No worktree is on disk.")}</p>
        {list}
        {images}
        <div class="callout info"><div><strong>"Kept: "</strong>"intent folders and pages, local and remote branches, pull requests and telemetry."{hides}</div></div>
        {hint}
        </div>
        <Buttons deletion cancel="Cancel">
            <button id="task-delete-confirm" type="button" class="btn btn-danger" on:click=move |_| deletion.confirm(&plan, None)>"Delete task"</button>
        </Buttons>
    }
    .into_any()
}

/// One intent of the first confirmation.
fn planned_intent(i: &Value) -> impl IntoView {
    let trees = rows_of(&i["worktrees"]);
    let unfinished = i["unfinished"] == true;
    let fate = match (i["stage"].as_str(), i["will_close"] == true) {
        (Some(stage), true) => {
            format!("Open at stage {stage}: will be closed without a pull request.")
        }
        (Some(stage), false) => format!("Already {stage}."),
        (None, _) => "Its state cannot be read, so it is not closed.".to_owned(),
    };
    let title = i["title"].as_str().map(|t| format!(" · {t}"));
    let none = trees.is_empty() && !unfinished;
    ui! {
        <li>
            <div><strong>{text(&i["id"])}</strong>{title}</div>
            {(i["session"] == true).then(|| ui! { <div>"A session is running. It will be stopped first."</div> })}
            <div>{fate}</div>
            {trees.iter().map(worktree_line).collect_view()}
            {unfinished.then(|| ui! { <div class="callout warn">"An earlier deletion did not finish. What is left of its worktrees will be deleted."</div> })}
            {none.then(|| ui! { <div class="text-muted">"No worktree"</div> })}
        </li>
    }
}

/// The second confirmation. A checkbox enables its button, so a double click or a held Enter
/// cannot pass both.
fn losses_step(
    deletion: Deletion,
    plan: Value,
    losses_code: String,
    changed: bool,
    paused: &[String],
) -> AnyView {
    let understood = RwSignal::new(false);
    let changed = changed.then(|| {
        ui! { <div id="task-delete-changed" class="callout err" role="alert">"The unsaved work changed after you confirmed. Nothing was deleted. Check the list again."</div> }
    });
    let note = session_note(paused);
    let note = (!note.is_empty()).then(|| {
        ui! { <div id="task-delete-paused" class="callout info" role="status"><div class="rm-text">{quoted(&note)}</div></div> }
    });
    let lost = rows_of(&plan["intents"])
        .iter()
        .flat_map(|i| {
            let id = text(&i["id"]);
            let losses = rows_of(&i["losses"]);
            losses
                .iter()
                .map(|l| lost_in_worktree(&id, l))
                .collect::<Vec<_>>()
        })
        .collect_view();
    ui! {
        <div class="modal-bd">
        {changed}
        {note}
        <p class="m-0 text-sm">"Deleting "<strong>{text(&plan["id"])}</strong>" also deletes this work. It is not on any branch and cannot be restored."</p>
        <ul id="task-delete-losses" class="rm-list text-sm">{lost}</ul>
        <label class="ack text-sm">
            <input id="task-delete-ack" type="checkbox" on:change=move |ev| understood.set(event_target_checked(&ev))/>
            <span>"I understand that this work will be lost"</span>
        </label>
        </div>
        <Buttons deletion cancel="Keep the task">
            <button id="task-delete-discard" type="button" class="btn btn-danger" disabled=move || !understood.get()
                on:click=move |_| deletion.confirm(&plan, Some(losses_code.clone()))>"Delete task and unsaved work"</button>
        </Buttons>
    }
    .into_any()
}

/// The unsaved work in one worktree.
fn lost_in_worktree(intent: &str, l: &Value) -> impl IntoView {
    let files = rows_of(&l["files"]).iter().map(text).collect();
    let hidden = rows_of(&l["hidden_files"]);
    let hidden = hidden
        .iter()
        .map(|h| format!("{} ({})", text(&h["path"]), text(&h["mark"])))
        .collect();
    let commits = rows_of(&l["commits"]).iter().map(text).collect();
    let lists = [
        ("Changed or untracked files", files),
        ("Edited files that git status hides", hidden),
        ("Commits on no branch, remote branch or tag", commits),
    ]
    .map(|(title, items): (&str, Vec<String>)| {
        (!items.is_empty()).then(|| {
            let items = items.into_iter().map(|item| ui! { <li>{item}</li> });
            ui! { <div>{title}</div><ul class="files">{items.collect_view()}</ul> }
        })
    });
    let path = text(&l["path"]);
    let warnings = rows_of(&l["unlistable"]);
    let warnings = warnings.iter().map(|r| {
        ui! { <div class="callout warn"><div class="rm-text">{quoted(&unlistable_text(r, &path))}</div></div> }
    });
    let more = l["more"].as_u64().unwrap_or(0);
    ui! {
        <li>
            <div><strong>{intent.to_owned()}</strong>" · "{text(&l["repo"])}</div>
            {warnings.collect_view()}
            {lists.collect_view()}
            {(more > 0).then(|| ui! { <div class="text-muted">{format!("and {more} more")}</div> })}
        </li>
    }
}

/// Why the loss in the worktree at `tree` cannot be listed completely.
fn unlistable_text(r: &Value, tree: &str) -> String {
    let path = text(&r["path"]);
    let note = r["note"].as_str().filter(|n| !n.is_empty());
    let note = note.map_or(String::new(), |n| format!(" ({n})"));
    let look = format!("What will be lost cannot be listed. Look in `{tree}` before you go on.");
    match r["reason"].as_str().unwrap_or_default() {
        "locked" => format!("Locked in git{note}. It can hold more work than is listed here."),
        "nested_worktree" => format!("Another git worktree is inside, at `{path}`{note}. It is deleted too and can hold more work."),
        "submodule" if path.is_empty() => "A submodule was removed or deinitialised here. Its commits are in the worktree's git folder and are deleted.".to_owned(),
        "submodule" => format!("A submodule is inside, at `{path}`. Its own commits can be lost."),
        "git_repository" => format!("Another git repository is inside, at `{path}`. Its commits, branches and files are not listed here and will be deleted too."),
        "not_a_worktree" => format!("Not a valid git worktree. {look}"),
        "clone_unreadable" => format!("Git cannot read the clone of this repo. {look}"),
        "link_or_file" => format!("`{tree}` is a link or a file. Only that is deleted; the target of a link stays."),
        "unreadable_entry" => format!("`{path}` cannot be read, so it is not known what is lost with it."),
        _ => format!("Git failed{note}. {look}"),
    }
}

/// What could not be deleted, and what was.
fn partial_step(deletion: Deletion, answer: &Value) -> AnyView {
    let intents = rows_of(&answer["intents"]);
    let failed = intents.iter().filter_map(|i| {
        let repos = rows_of(&i["repos"]);
        let errors: Vec<String> = repos
            .iter()
            .chain([i])
            .filter_map(|r| r["error"].as_str().map(str::to_owned))
            .collect();
        let lines = errors
            .iter()
            .map(|e| ui! { <p class="m-0">{quoted(e)}</p> });
        let lines = lines.collect_view();
        (!errors.is_empty()).then(|| {
            ui! {
                <div class="callout err" role="alert"><div class="rm-text flex flex-col gap-1">
                    <strong>{text(&i["id"])}</strong>{lines}
                </div></div>
            }
        })
    });
    let error = answer["error"].as_str().map(|e| {
        ui! { <div class="callout err" role="alert"><div class="rm-text">{quoted(e)}</div></div> }
    });
    let mut done = Vec::new();
    for i in &intents {
        let repos = rows_of(&i["repos"]);
        let removed = repos.iter().filter(|r| r["removed"] == true);
        done.extend(removed.map(|r| format!("{} of {}", text(&r["name"]), text(&i["id"]))));
    }
    let closed: Vec<String> = rows_of(&answer["closed"]).iter().map(text).collect();
    let mut note = String::new();
    for (what, names) in [("Deleted", done), ("Closed", closed)] {
        if !names.is_empty() {
            note += &format!("{what}: {}. ", names.join(", "));
        }
    }
    let warnings = rows_of(&answer["warnings"]);
    let warnings = warnings.iter().map(|w| {
        ui! { <div class="callout warn"><div class="rm-text">{quoted(&text(w))}</div></div> }
    });
    ui! {
        <div class="modal-bd">
        <div id="task-delete-result" class="flex flex-col gap-2">{failed.collect_view()}{error}{warnings.collect_view()}</div>
        <p class="m-0 text-sm rm-text">{note}"The task stays until the rest is deleted."</p>
        </div>
        <Buttons deletion cancel="Close" retry="Try again"/>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};

    /// The dialog at `step`: its HTML, and the text without tags.
    fn dialog(step: Step) -> (String, String) {
        let html = render(Mode::Hub, move || {
            provide_context(leptos_router::location::RequestUrl::new("/board/task/t-1"));
            let id = Signal::derive(|| "t-1".to_owned());
            let deletion = Deletion::new(id, RwSignal::new(String::new()), RwSignal::new(0));
            deletion.step.set(Some(step));
            ui! { <leptos_router::components::Router><DeleteDialog deletion/></leptos_router::components::Router> }
        });
        let parts = html
            .split('<')
            .map(|p| p.split_once('>').map_or(p, |x| x.1));
        let text = parts.collect::<String>();
        (html, text)
    }

    fn plan() -> Value {
        json!({"id": "t-1", "title": "Old idea", "plan": "code-1", "refused": null, "intents": [
            {"id": "limit", "title": "Limit", "stage": "build", "will_close": true, "session": true, "unfinished": false,
             "worktrees": [{"repo": "api", "path": "/w/limit/api", "ignored": [".env", "target/"], "ignored_more": 0},
                           {"repo": "web", "path": "/w/limit/web", "ignored": null, "ignored_more": 0}],
             "losses": [
                {"repo": "api", "path": "/w/limit/api", "files": ["notes.txt"], "hidden_files": [{"path": "a.toml", "mark": "skip-worktree"}],
                 "commits": ["4f0c2ab9 Try"], "more": 3, "unlistable": null},
                {"repo": "web", "path": "/w/limit/web", "files": [], "hidden_files": [], "commits": [], "more": 0,
                 "unlistable": [{"reason": "not_a_worktree", "path": ""}, {"reason": "locked", "path": "", "note": "backup"}]}]},
            {"id": "docs", "title": "Docs", "stage": "done", "will_close": false, "session": false, "unfinished": true, "worktrees": [], "losses": []},
            {"id": "odd", "title": null, "stage": null, "will_close": false, "session": false, "unfinished": false, "worktrees": [], "losses": []}]})
    }

    fn refusal(code: &str, more: Value) -> Result<Value, ApiError> {
        let mut body =
            json!({"error": code, "message": format!("message of {code}"), "paused": []});
        for (k, v) in more.as_object().unwrap() {
            body[k] = v.clone();
        }
        Err(ApiError::Status(409, body))
    }

    /// AC3
    #[test]
    fn first_step_names_what_is_closed_stopped_deleted_and_kept() {
        let (html, text) = dialog(after_plan("t-1", Ok(plan()), false));
        for want in [
            "Delete t-1",
            "Old idea. This cannot be undone.",
            "limit · Limit",
            "A session is running. It will be stopped first.",
            "Open at stage build: will be closed without a pull request.",
            "Deletes /w/limit/api, with git-ignored files: .env, target/",
            "Deletes /w/limit/web. Its git-ignored files cannot be listed.",
            "Already done.",
            "An earlier deletion did not finish.",
            "Its state cannot be read",
            "Kept: intent folders and pages, local and remote branches, pull requests and telemetry.",
            "leave the Monitor list",
            "Unsaved work was found.",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        assert!(html.contains("id=\"task-delete-confirm\""));
        assert!(!html.contains("task-delete-plan-changed"));
        assert!(!html.contains("task-delete-images"));
        let mut with_images = plan();
        with_images["images"] = json!(2);
        let (_, text) = dialog(after_plan("t-1", Ok(with_images), false));
        assert!(text.contains("Its images are deleted too, with the Claude Code transcripts"));

        let none =
            json!({"id": "t-1", "title": "New", "plan": "c", "refused": null, "intents": []});
        let (html, text) = dialog(after_plan("t-1", Ok(none), false));
        assert!(text.contains("No worktree is on disk."), "{text}");
        assert!(!html.contains("task-delete-hint") && !text.contains("Monitor list"));
    }

    /// AC9
    #[test]
    fn second_step_lists_the_unsaved_work_and_starts_disabled() {
        let more =
            json!({"plan": plan(), "losses_code": "code-2", "changed": false, "paused": ["limit"]});
        let step = after_deletion("t-1", refusal("unsaved_work", more));
        let (html, text) = dialog(step);
        for want in [
            "Unsaved work will be lost",
            "limit · api",
            "Changed or untracked filesnotes.txt",
            "Edited files that git status hidesa.toml (skip-worktree)",
            "Commits on no branch, remote branch or tag4f0c2ab9 Try",
            "and 3 more",
            "Look in /w/limit/web before you go on.",
            "Locked in git (backup).",
            "The session of limit was stopped and stays paused; Resume continues it.",
            "Keep the task",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        let at = html.find("id=\"task-delete-discard\"").unwrap();
        let tag = &html[at..at + html[at..].find('>').unwrap()];
        assert!(tag.contains("disabled"), "{tag}");
        assert!(!html.contains("task-delete-changed"));

        let more = json!({"plan": plan(), "losses_code": "code-3", "changed": true});
        let (html, _) = dialog(after_deletion("t-1", refusal("unsaved_work", more)));
        assert!(html.contains("task-delete-changed"));
    }

    #[test]
    fn answers_of_the_hub_give_the_next_step() {
        let changed = after_deletion("t-1", refusal("plan_changed", json!({"plan": plan()})));
        let (html, text) = dialog(changed);
        assert!(html.contains("task-delete-plan-changed") && html.contains("task-delete-confirm"));
        assert!(text.contains("message of plan_changed"), "{text}");

        assert_eq!(
            after_deletion("t-1", refusal("busy", json!({}))),
            Step::Refused("message of busy".into())
        );
        let gone = || {
            Err(ApiError::Status(
                404,
                json!({"error": "no_task", "message": "no task t-1"}),
            ))
        };
        assert_eq!(
            after_plan("t-1", gone(), false),
            Step::Refused("no task t-1".into())
        );
        assert_eq!(
            after_plan("t-1", gone(), true),
            Step::Deleted("Deleted t-1.".into())
        );
        let done = |repos: Value| {
            let answer = json!({"id": "t-1", "deleted": true, "closed": [], "warnings": ["`api`: odd"],
                "intents": [{"id": "limit", "removed": true, "repos": repos}]});
            after_deletion("t-1", Ok(answer))
        };
        assert_eq!(
            done(json!([{"name": "api", "removed": true}])),
            Step::Deleted("Deleted t-1 and its worktrees. Warning: api: odd".into())
        );
        assert_eq!(
            done(json!([])),
            Step::Deleted("Deleted t-1. Warning: api: odd".into())
        );
    }

    /// A browser that gave up waiting says nothing about the deletion.
    #[test]
    fn no_answer_is_not_a_failure_and_a_refusal_offers_another_try() {
        let (html, text) = dialog(after_deletion("t-1", Err(ApiError::Network)));
        assert!(
            text.contains("The deletion may still be running.") && text.contains("Check again")
        );
        assert!(!html.contains("callout err") && !html.contains("role=\"alert\""));

        let refused = json!({"id": "t-1", "intents": [], "refused": {"code": "base_clone_inside", "message": "`/w/api` is the clone."}});
        let (html, text) = dialog(after_plan("t-1", Ok(refused), false));
        assert!(
            text.contains("/w/api is the clone. Nothing was deleted."),
            "{text}"
        );
        assert!(html.contains("task-delete-retry") && !html.contains("task-delete-confirm"));
    }

    /// AC18
    #[test]
    fn partial_result_names_what_failed_and_what_is_gone() {
        let answer = json!({"id": "t-1", "deleted": false, "closed": ["limit"], "warnings": [], "intents": [
            {"id": "limit", "removed": false, "repos": [{"name": "api", "removed": true},
                {"name": "web", "removed": false, "error": "`web`: could not delete `/t/web`: denied"}]},
            {"id": "docs", "removed": true, "repos": [{"name": "web", "removed": true}]}]});
        let (html, text) = dialog(after_deletion("t-1", Ok(answer)));
        for want in [
            "Some worktrees could not be deleted",
            "limitweb: could not delete /t/web: denied",
            "Deleted: api of limit, web of docs. Closed: limit. The task stays until the rest is deleted.",
            "Try again",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        assert_eq!(html.matches("callout err").count(), 1);
    }
}

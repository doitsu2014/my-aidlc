//! The editor of a stage's file, in the place of its report. A save goes to the gate as it was
//! written; the dialog says first which stages will run again. The hub decides what may be saved;
//! whatever it refuses, the typed text stays.

use super::client::{confirm, focus, spawn, ApiError};
use super::editor::MarkdownEditor;
use super::format::{badge_class, file_of, stage_names, STAGES};
use super::intent_state::IntentUi;
use super::palette::next_tick;
use super::settings::{rows_of, text};
use super::{ui, Modal};
use leptos::prelude::*;
use serde_json::{json, Value};

/// Why the last save did not happen.
#[derive(Clone, Debug, PartialEq)]
enum Problem {
    Refused(String),
    /// The file is another one now: its text, and the version to build on.
    Changed {
        theirs: String,
        opened: String,
    },
}

/// The file a person edits. It is kept with the page, so another tab or stage loses no text.
#[derive(Clone, Copy)]
pub struct Editing {
    stage: RwSignal<Option<&'static str>>,
    text: RwSignal<String>,
    /// The text as it was opened, to see whether anything was typed.
    before: RwSignal<String>,
    /// The version of the file the text builds on.
    opened: RwSignal<String>,
    problem: RwSignal<Option<Problem>>,
    /// What a save does (`edit` of the hub's answer), while the dialog asks.
    asking: RwSignal<Option<Value>>,
    /// Why the dialog asks a second time.
    again: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
}

impl Editing {
    /// No file is open.
    pub fn closed() -> Self {
        Editing {
            stage: RwSignal::new(None),
            text: RwSignal::new(String::new()),
            before: RwSignal::new(String::new()),
            opened: RwSignal::new(String::new()),
            problem: RwSignal::new(None),
            asking: RwSignal::new(None),
            again: RwSignal::new(None),
            busy: RwSignal::new(false),
        }
    }

    /// Whether the editor stands in the place of this stage's report.
    pub fn shows(self, stage: Option<usize>) -> bool {
        self.stage.get().is_some() && self.stage.get() == stage.map(|i| STAGES[i])
    }

    /// The stage whose file has typed text that is not saved.
    fn unsaved(self) -> Option<&'static str> {
        let stage = self.stage.try_get_untracked().flatten()?;
        let same = self
            .text
            .with_untracked(|t| self.before.with_untracked(|b| t == b));
        (!same).then_some(stage)
    }

    /// The typed text may go: nothing was typed, or the person says so.
    fn may_drop(self) -> bool {
        self.unsaved()
            .is_none_or(|stage| confirm(&format!("Drop your changes to {}?", file_of(stage))))
    }

    /// Asks before the page `own` (its path) is left with text that is not saved, until it is gone.
    pub fn guard(self, own: String) {
        #[cfg(not(feature = "hydrate"))]
        let _ = own;
        #[cfg(feature = "hydrate")]
        super::client::guard_page(
            own,
            move || self.unsaved().is_some(),
            move || {
                let may_go = self.may_drop();
                if may_go {
                    self.clear();
                }
                may_go
            },
        );
    }

    fn open(self, stage: &'static str, answer: &Value) {
        if self.busy.get_untracked() || !self.may_drop() {
            return;
        }
        self.clear();
        self.text.set(text(&answer["text"]));
        self.before.set(text(&answer["text"]));
        self.opened.set(text(&answer["opened"]));
        self.stage.set(Some(stage));
        next_tick(|| focus(CANCEL));
    }

    fn clear(self) {
        self.stage.set(None);
        self.problem.set(None);
        self.asking.set(None);
        self.again.set(None);
        self.busy.set(false);
    }

    fn close(self) {
        if self.may_drop() {
            self.clear();
            next_tick(|| focus(EDIT));
        }
    }

    fn save(self, cx: IntentUi) {
        let Some(stage) = self.stage.get_untracked() else {
            return;
        };
        let resets = self
            .asking
            .with_untracked(|a| a.as_ref().map(|a| a["resets"].clone()));
        let body = json!({"text": self.text.get_untracked(),
            "opened": self.opened.get_untracked(), "resets": resets});
        let path = cx.path(&format!("artifacts/{stage}"));
        self.busy.set(true);
        self.again.set(None);
        spawn(async move {
            let answer = cx.session().send("PUT", &path, &body).await;
            // The person left the page: nothing shows the answer.
            if self.busy.try_set(false).is_some() {
                return;
            }
            match after_save(answer) {
                After::Saved(note) => {
                    self.clear();
                    cx.msg.set(note);
                    cx.reload();
                    next_tick(|| focus(EDIT));
                }
                After::AskAgain { resets, why } => {
                    self.asking.update(|a| {
                        if let Some(a) = a {
                            a["resets"] = resets;
                        }
                    });
                    self.again.set(Some(why));
                }
                After::Not(problem) => {
                    self.asking.set(None);
                    self.problem.set(Some(problem));
                    cx.reload();
                    next_tick(|| focus(PROBLEM));
                }
            }
        });
    }
}

const EDIT: &str = "file-edit";
const CANCEL: &str = "file-cancel";
const PROBLEM: &str = "file-problem";

/// What the page does with the hub's answer to a save.
#[derive(Debug, PartialEq)]
enum After {
    Saved(String),
    /// Other stages would be reset than the person was told.
    AskAgain {
        resets: Value,
        why: String,
    },
    Not(Problem),
}

fn after_save(answer: Result<Value, ApiError>) -> After {
    match answer {
        Ok(v) => {
            let warning = v["warning"].as_str().map(|w| format!(" Warning: {w}"));
            After::Saved(format!(
                "Saved. It waits for review.{}",
                warning.unwrap_or_default()
            ))
        }
        Err(ApiError::Status(_, body)) if body["error"] == "file_changed" => {
            After::Not(Problem::Changed {
                theirs: text(&body["text"]),
                opened: text(&body["opened"]),
            })
        }
        Err(ApiError::Status(_, body)) if body["error"] == "resets_changed" => After::AskAgain {
            resets: body["resets"].clone(),
            why: text(&body["message"]),
        },
        Err(e) => After::Not(Problem::Refused(e.to_string())),
    }
}

/// What saving the file of `stage` does, one sentence each; `edit` is the hub's answer.
fn consequences(stage: &str, edit: &Value) -> Vec<String> {
    let mut out = vec![if edit["becomes"] == "plan" {
        "The plan must be accepted again, then Build runs again.".to_owned()
    } else {
        format!("{} needs approval again.", stage_names(&json!([stage])))
    }];
    if !rows_of(&edit["resets"]).is_empty() {
        out.push(format!(
            "These stages run again and cost tokens: {}.",
            stage_names(&edit["resets"])
        ));
    }
    let gate = match edit["policy"].as_str() {
        Some("delegated") if !matches!(stage, "deploy" | "maintain") => {
            " Gate policy: delegated, so an agent reviews it."
        }
        _ => " A person decides at the gate.",
    };
    out.push(format!(
        "Your text goes to the gate as you wrote it. Saving does not approve it.{gate}"
    ));
    if edit["closes_questions"] == true {
        out.push("The open questions of the session are closed without an answer.".to_owned());
    }
    out.push("Commits and pull requests already made are not undone.".to_owned());
    out
}

/// The Edit button of the open report, or the editor in its place. `answer` is what the hub said
/// about the file: its text and error.
#[component]
pub fn ArtifactEditor(
    cx: IntentUi,
    stage: Memo<Option<usize>>,
    answer: Memo<(Option<Value>, Option<String>)>,
) -> impl IntoView {
    let e = cx.editing;
    let edit = Memo::new(move |_| {
        answer.with(|(a, _)| {
            a.as_ref()
                .filter(|a| a["text"].is_string())
                .map_or(Value::Null, |a| a["edit"].clone())
        })
    });
    let row = Memo::new(move |_| {
        let i = stage.get()?;
        cx.intent.with(|s| {
            rows_of(&s["stages"])
                .into_iter()
                .find(|r| r["stage"] == STAGES[i])
        })
    });
    let view = move || {
        let at = stage.get()?;
        if e.shows(Some(at)) {
            return Some(ui! { <Editor cx stage=STAGES[at] edit row/> }.into_any());
        }
        let changed = row.with(|r| r.as_ref().is_some_and(|r| r["file_changed"] == true));
        let changed = changed.then(|| {
            ui! { <div id="file-changed" class="callout warn" role="status">"This file changed after its approval."</div> }
        });
        let button = edit.with(|v| {
            v.is_object()
                .then(|| (v["allowed"] == true, text(&v["reason"])))
        });
        let button = button.map(|(allowed, reason)| {
            let open = move |_| {
                answer.with_untracked(|(a, _)| {
                    if let Some(a) = a {
                        e.open(STAGES[at], a);
                    }
                })
            };
            let reason = (!allowed).then(|| {
                ui! { <span id="file-edit-reason" class="text-xs text-muted">{reason}</span> }
            });
            ui! {
                <div class="flex flex-wrap items-center gap-2">
                    <button id=EDIT type="button" class="btn btn-sm" disabled=!allowed aria-describedby=(!allowed).then_some("file-edit-reason") on:click=open>"Edit"</button>
                    {reason}
                </div>
            }
        });
        Some(ui! { {changed}{button} }.into_any())
    };
    view
}

#[component]
fn Editor(
    cx: IntentUi,
    stage: &'static str,
    edit: Memo<Value>,
    row: Memo<Option<Value>>,
) -> impl IntoView {
    let e = cx.editing;
    let file = file_of(stage);
    let allowed = Memo::new(move |_| edit.with(|v| v["allowed"] == true));
    let status = move || {
        let status = row.with(|r| r.as_ref().map(|r| text(&r["status"])))?;
        Some(ui! { <span class=badge_class(&status)>{status.clone()}</span> })
    };
    let read_only = move || {
        (!allowed.get()).then(|| {
            let reason = edit.with(|v| text(&v["reason"]));
            ui! { <div id="file-read-only" class="callout info" role="status"><div><strong>"Read-only. "</strong>{reason}" Your text is still here."</div></div> }
        })
    };
    let area = move || {
        if allowed.get() {
            ui! { <MarkdownEditor label=file value=e.text id="file-text" large=true/> }.into_any()
        } else {
            ui! { <textarea id="file-text" readonly rows="16" class="w-full font-mono" aria-label=file prop:value=move || e.text.get()></textarea> }.into_any()
        }
    };
    let ask = move |_| {
        e.again.set(None);
        e.asking.set(Some(edit.get_untracked()));
    };
    let blocked = move || !allowed.get() || e.busy.get();
    let close_dialog = Callback::new(move |()| {
        if !e.busy.get_untracked() {
            e.asking.set(None);
        }
    });
    let says = move || {
        let lines = e
            .asking
            .with(|a| a.as_ref().map(|a| consequences(stage, a)))
            .unwrap_or_default();
        lines
            .into_iter()
            .map(|l| ui! { <p class="m-0 text-sm">{l}</p> })
            .collect_view()
    };
    let again = move || {
        e.again
            .get()
            .map(|why| ui! { <div class="callout warn" role="alert">{why}</div> })
    };
    ui! {
        {read_only}
        <Trouble e file/>
        <div class="flex items-center gap-2 text-sm"><strong class="font-mono">{file}</strong>{status}</div>
        {area}
        <div class="flex justify-end gap-2">
            <button id=CANCEL type="button" class="btn" disabled=move || e.busy.get() on:click=move |_| e.close()>"Cancel"</button>
            <button id="file-save" type="button" class="btn btn-primary" disabled=blocked on:click=ask>"Save…"</button>
        </div>
        <Modal title=format!("Save {file}?") open=Signal::derive(move || e.asking.with(Option::is_some)) narrow=true cancel=close_dialog>
            <div class="modal-bd">{again}<div id="file-consequences" class="stack">{says}</div></div>
            <div class="modal-ft">
                <button id="file-save-cancel" type="button" class="btn" disabled=move || e.busy.get() on:click=move |_| close_dialog.run(())>"Cancel"</button>
                <button id="file-save-confirm" type="button" class="btn btn-primary" disabled=blocked on:click=move |_| e.save(cx)>
                    {move || if e.busy.get() { "Saving…" } else { "Save and send to the gate" }}
                </button>
            </div>
        </Modal>
    }
}

/// Why the last save did not happen; both versions when the file changed.
#[component]
fn Trouble(e: Editing, file: &'static str) -> impl IntoView {
    move || {
        Some(match e.problem.get()? {
            Problem::Refused(why) => ui! {
                <div id=PROBLEM tabindex="-1" class="callout err" role="alert"><div class="whitespace-pre-wrap break-words"><strong>"Not saved. "</strong>{why}" Your text is still here."</div></div>
            }
            .into_any(),
            Problem::Changed { theirs, opened } => {
                let mine = e.text.get_untracked();
                let shown = theirs.clone();
                let version = opened.clone();
                let keep = move |_| {
                    e.opened.set(version.clone());
                    e.problem.set(None);
                    next_tick(|| focus("file-save"));
                };
                let take = move |_| {
                    if e.may_drop() {
                        e.text.set(theirs.clone());
                        e.before.set(theirs.clone());
                        e.opened.set(opened.clone());
                        e.problem.set(None);
                        next_tick(|| focus("file-save"));
                    }
                };
                ui! {
                    <div id=PROBLEM tabindex="-1" class="callout err" role="alert"><div class="min-w-0 w-full">
                        <div><strong>"Not saved. "</strong>{format!("{file} changed after you opened it. Your text is still here.")}</div>
                        <div class="grid gap-2 sm:grid-cols-2 my-2">
                            <div class="min-w-0"><strong>"Your text"</strong><pre id="file-mine" tabindex="0" class="max-h-64 overflow-auto whitespace-pre-wrap break-words">{mine}</pre></div>
                            <div class="min-w-0"><strong>"In the file now"</strong><pre id="file-theirs" tabindex="0" class="max-h-64 overflow-auto whitespace-pre-wrap break-words">{shown}</pre></div>
                        </div>
                        <div class="flex flex-wrap gap-2">
                            <button id="file-keep" type="button" class="btn btn-sm" on:click=keep>"Keep my text and replace this version"</button>
                            <button id="file-take" type="button" class="btn btn-sm" on:click=take>"Use the version in the file"</button>
                        </div>
                    </div></div>
                }
                .into_any()
            }
        })
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};

    fn edit(allowed: bool) -> Value {
        json!({"allowed": allowed, "reason": (!allowed).then_some("Pause the intent or wait."),
            "becomes": "ready", "resets": ["build", "test"], "closes_questions": false, "policy": "delegated"})
    }

    /// The editor area of the design's report; `typed` is the text of an open editor.
    fn pane(edit: Value, changed: bool, typed: Option<&'static str>, p: Option<Problem>) -> String {
        render(Mode::Hub, move || {
            let cx = IntentUi::of(json!({"id": "i", "stage": "build", "stages": [
                {"stage": "design", "status": "approved", "artifact": "x/spec.md", "file_changed": changed}]}));
            if let Some(typed) = typed {
                cx.editing.stage.set(Some("design"));
                cx.editing.text.set(typed.to_owned());
                cx.editing.problem.set(p);
            }
            let answer = json!({"text": "The report.", "opened": "v1", "edit": edit});
            let answer = Memo::new(move |_| (Some(answer.clone()), None));
            ui! { <ArtifactEditor cx stage=Memo::new(|_| Some(1)) answer/> }
        })
    }

    #[test]
    fn edit_button_says_why_it_is_disabled() {
        let html = pane(edit(true), false, None, None);
        assert!(html.contains(">Edit</button>"), "{html}");
        assert!(!html.contains(" disabled") && !html.contains("file-changed"));

        let html = pane(edit(false), true, None, None);
        assert!(html.contains(" disabled"), "{html}");
        assert!(html.contains("Pause the intent or wait."), "{html}");
        assert!(html.contains("This file changed after its approval."));

        // The hub could not tell what a save does: only that it is not possible, and why.
        let failed = json!({"allowed": false, "reason": "The gate cannot be read."});
        let html = pane(failed, false, None, None);
        assert!(html.contains(" disabled"), "{html}");
        assert!(html.contains("The gate cannot be read."), "{html}");
    }

    #[test]
    fn open_editor_is_read_only_while_a_session_runs() {
        let html = pane(edit(false), false, Some("My words"), None);
        assert!(html.contains("Read-only."), "{html}");
        assert!(html.contains(" readonly"), "{html}");
        let save = &html[html.find("id=\"file-save\"").unwrap()..];
        assert!(save[..save.find('>').unwrap()].contains("disabled"));
    }

    #[test]
    fn a_changed_file_shows_both_versions() {
        let problem = Problem::Changed {
            theirs: "Their words".into(),
            opened: "v2".into(),
        };
        let html = pane(edit(true), false, Some("My words"), Some(problem));
        for part in [
            "spec.md changed after you opened it",
            "My words",
            "Their words",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
    }

    #[test]
    fn dialog_lists_the_stages_that_run_again() {
        let says = consequences("design", &edit(true)).join("\n");
        for part in [
            "Design needs approval again.",
            "cost tokens: Build, Test.",
            "an agent reviews it",
            "not undone",
        ] {
            assert!(says.contains(part), "{part}: {says}");
        }
        assert!(!says.contains("questions"), "{says}");

        let plan =
            json!({"becomes": "plan", "resets": [], "closes_questions": true, "policy": "human"});
        let says = consequences("build", &plan).join("\n");
        assert!(says.contains("plan must be accepted again"), "{says}");
        assert!(says.contains("A person decides"), "{says}");
        assert!(says.contains("questions"), "{says}");
        assert!(!says.contains("cost tokens"), "{says}");
    }

    #[test]
    fn refused_save_keeps_the_text_and_says_why() {
        let refused = |body: Value| after_save(Err(ApiError::Status(409, body)));
        assert_eq!(
            refused(json!({"error": "incomplete", "message": "missing ## Risks"})),
            After::Not(Problem::Refused("missing ## Risks".into()))
        );
        assert_eq!(
            refused(json!({"error": "file_changed", "message": "m", "text": "t", "opened": "v2"})),
            After::Not(Problem::Changed {
                theirs: "t".into(),
                opened: "v2".into()
            })
        );
        assert_eq!(
            refused(json!({"error": "resets_changed", "message": "m", "resets": ["test"]})),
            After::AskAgain {
                resets: json!(["test"]),
                why: "m".into()
            }
        );
        assert_eq!(
            after_save(Ok(json!({"warning": "w"}))),
            After::Saved("Saved. It waits for review. Warning: w".into())
        );
    }
}

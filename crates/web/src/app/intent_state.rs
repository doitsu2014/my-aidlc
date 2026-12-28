//! The state of one intent's page: what the hub last answered, and what the person has open. It
//! outlives every reload, so a refresh never closes a form, loses a draft or moves the tab.
//! The rules (what may be sent, and where) are pure functions in `format.rs`.

use super::client::{self, confirm, copy_text, focus, spawn, use_session, ApiError, Session};
use super::format::{
    after_load, back_default, bound_revision, decision_stage, holder, may_send, pending_questions,
    press, sent_text, situation, submit, Act, Decision, Draft, Form, Holder, IntentTab, Load,
    Press, Review, STAGES,
};
use super::palette::next_tick;
use leptos::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The intent and the report its waiting decision is about. They are two requests, and they are
/// only ever replaced together: the revision a decision carries is the one of the text on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub intent: Value,
    /// The artifact answer of the stage whose decision waits; `None` when no decision waits. An
    /// error only when the first load got no report.
    pub report: Option<Result<Value, ApiError>>,
}

/// How often a report may change between the two requests before a load gives up.
const LOAD_TRIES: usize = 3;

/// A load that did not bring a whole page; `intent` when only the report is missing.
struct Failed {
    error: ApiError,
    intent: Option<Value>,
}

async fn fetch_page(session: Session, id: &str) -> Result<Page, Box<Failed>> {
    let mut last = Value::Null;
    for _ in 0..LOAD_TRIES {
        let intent = session
            .get(&format!("/api/intents/{id}"))
            .await
            .map_err(|error| {
                Box::new(Failed {
                    error,
                    intent: None,
                })
            })?;
        let Some(stage) = decision_stage(&intent) else {
            return Ok(Page {
                intent,
                report: None,
            });
        };
        // Always read, also at the same revision: a file edited without a new report keeps it.
        match session
            .get(&format!("/api/intents/{id}/artifacts/{stage}"))
            .await
        {
            Err(error) => {
                return Err(Box::new(Failed {
                    error,
                    intent: Some(intent),
                }))
            }
            Ok(report) if report["revision"].as_str() == bound_revision(&intent).as_deref() => {
                return Ok(Page {
                    intent,
                    report: Some(Ok(report)),
                })
            }
            // A report arrived between the two requests.
            Ok(_) => last = intent,
        }
    }
    Err(Box::new(Failed {
        error: ApiError::Status(
            409,
            json!({"message": "the report keeps changing; try again in a moment"}),
        ),
        intent: Some(last),
    }))
}

/// The loads of the page: only the newest one's answer counts.
#[derive(Default)]
struct Loader {
    last: u32,
    running: bool,
    /// "Reload to review" was pressed; a load that replaces that one takes it over.
    asked: bool,
    /// A request was accepted: the buttons come back when the page shows its result.
    release: bool,
}

/// The choices and the own text for one question.
pub type Answer = (Vec<String>, String);

/// The answers to a session's questions, by question id.
pub type Answers = BTreeMap<String, Answer>;

#[derive(Clone, Copy)]
pub struct IntentUi {
    session: Session,
    id: StoredValue<String>,
    loader: StoredValue<Loader>,
    pub page: RwSignal<Option<Page>>,
    /// The intent of `page`; null before the first answer.
    pub intent: Memo<Value>,
    /// The hub session: the answer of `/api/intents/<id>/session`, null before the first one.
    pub live: RwSignal<Value>,
    /// Why there is no page at all.
    pub no_page: RwSignal<Option<ApiError>>,
    /// Why the last refresh failed; the page still shows the one before.
    pub not_refreshed: RwSignal<Option<String>>,
    /// Counts the finished loads: what is read beside the page is read again with it.
    pub loads: RwSignal<u32>,
    pub tab: RwSignal<IntentTab>,
    /// The stage card the person chose; `None` follows the intent.
    pub stage: RwSignal<Option<usize>>,
    /// The stage file a person edits.
    pub editing: super::artifact_editor::Editing,
    pub form: RwSignal<Option<Form>>,
    drafts: [RwSignal<String>; Form::ALL.len()],
    pub back_to: RwSignal<String>,
    pub answers: RwSignal<Answers>,
    pub review: RwSignal<Review>,
    /// A request is on its way, or the page does not show its result yet.
    pub busy: RwSignal<bool>,
    /// The Commit, PR or close dialog is open.
    pub wip: RwSignal<bool>,
    pub wip_run: WipRun,
    pub msg: RwSignal<String>,
    /// The follow-up intent started from this page.
    pub followed: RwSignal<Option<String>>,
}

/// The request of the Commit, PR or close dialog and what came of it. It outlives the dialog's
/// content: closing the dialog does not stop the request, and its answer reloads the page.
#[derive(Clone, Copy)]
pub struct WipRun {
    pub busy: RwSignal<bool>,
    pub msg: RwSignal<String>,
    pub result: RwSignal<Vec<String>>,
}

impl WipRun {
    fn new() -> Self {
        WipRun {
            busy: RwSignal::new(false),
            msg: RwSignal::new(String::new()),
            result: RwSignal::new(Vec::new()),
        }
    }

    pub fn clear(self) {
        self.msg.set(String::new());
        self.result.set(Vec::new());
    }
}

impl IntentUi {
    pub fn new(id: String) -> Self {
        let page = RwSignal::new(None::<Page>);
        IntentUi {
            session: use_session(),
            id: StoredValue::new(id),
            loader: StoredValue::new(Loader::default()),
            page,
            intent: Memo::new(move |_| {
                page.with(|p| p.as_ref().map_or(Value::Null, |p| p.intent.clone()))
            }),
            live: RwSignal::new(Value::Null),
            no_page: RwSignal::new(None),
            not_refreshed: RwSignal::new(None),
            loads: RwSignal::new(0),
            tab: RwSignal::new(IntentTab::Report),
            stage: RwSignal::new(None),
            editing: super::artifact_editor::Editing::closed(),
            form: RwSignal::new(None),
            drafts: Form::ALL.map(|_| RwSignal::new(String::new())),
            back_to: RwSignal::new(String::new()),
            answers: RwSignal::new(Answers::new()),
            review: RwSignal::new(Review::Current),
            busy: RwSignal::new(false),
            wip: RwSignal::new(false),
            wip_run: WipRun::new(),
            msg: RwSignal::new(String::new()),
            followed: RwSignal::new(None),
        }
    }

    /// The page of `intent` as its first load leaves it (tests).
    #[cfg(all(test, feature = "ssr"))]
    pub fn of(intent: Value) -> Self {
        let cx = IntentUi::new(super::settings::text(&intent["id"]));
        let report = decision_stage(&intent).map(|_| Ok(json!({"text": "The report."})));
        cx.show_page(None, Page { intent, report }, false);
        cx
    }

    pub fn id(self) -> String {
        self.id.get_value()
    }

    /// `/api/intents/<id>/<route>`
    pub fn path(self, route: &str) -> String {
        self.id
            .with_value(|id| format!("/api/intents/{id}/{route}"))
    }

    pub fn session(self) -> Session {
        self.session
    }

    pub fn draft(self, form: Form) -> RwSignal<String> {
        self.drafts[form as usize]
    }

    /// A text for a decision is written, in the open form or in a closed one.
    pub fn has_decision_draft(self) -> bool {
        Form::ALL
            .iter()
            .filter(|f| f.decides())
            .any(|f| self.draft(*f).with(|d| !d.trim().is_empty()))
    }

    // ---- Loading ----

    pub fn reload(self) {
        self.load(false);
    }

    /// Reads the page again. `asked`: the person wants to review what is there now.
    pub fn load(self, asked: bool) {
        let number = self.loader.try_update_value(|l| {
            l.last += 1;
            l.running = true;
            l.asked |= asked;
            l.last
        });
        spawn(async move {
            let Some(id) = self.id.try_get_value() else {
                return;
            };
            let got = fetch_page(self.session, &id).await;
            // A newer load replaced this one, or the person left the page.
            if number.is_some() && self.loader.try_with_value(|l| l.last) == number {
                self.finish(got);
            }
        });
    }

    pub fn is_loading(self) -> bool {
        self.loader.with_value(|l| l.running)
    }

    fn finish(self, got: Result<Page, Box<Failed>>) {
        let mut asked = false;
        let mut release = false;
        self.loader.update_value(|l| {
            l.running = false;
            asked = std::mem::take(&mut l.asked);
            release = std::mem::take(&mut l.release);
        });
        let before = self.page.get_untracked();
        match (got, before) {
            (Ok(new), before) => {
                self.not_refreshed.set(None);
                self.no_page.set(None);
                self.show_page(before, new, asked);
            }
            (Err(f), Some(_)) => {
                let text = format!("Could not refresh: {}", f.error);
                self.not_refreshed.set(Some(text));
            }
            (Err(f), None) => match f.intent {
                Some(intent) => {
                    let report = Some(Err(f.error));
                    self.show_page(None, Page { intent, report }, false);
                    self.review.set(Review::Locked);
                }
                None => self.no_page.set(Some(f.error)),
            },
        }
        if release {
            self.busy.set(false);
        }
        self.loads.update(|n| *n += 1);
    }

    fn show_page(self, before: Option<Page>, new: Page, asked: bool) {
        let mut to_top = false;
        match &before {
            None => {
                self.tab
                    .set(situation(&new.intent).map_or(IntentTab::Report, |s| s.tab));
                self.back_to.set(back_default(&new.intent).to_owned());
            }
            Some(old) => {
                let (old, new) = (&old.intent, &new.intent);
                let load = Load {
                    asked,
                    stage_changed: old["stage"] != new["stage"],
                    revision_changed: bound_revision(old) != bound_revision(new),
                    // Read now: text typed while the answer was on its way counts.
                    work_open: untrack(|| {
                        self.form.get().is_some_and(Form::decides) || self.has_decision_draft()
                    }),
                };
                let review = after_load(self.review.get_untracked(), load);
                to_top = load.revision_changed && review == Review::Current;
                if load.stage_changed {
                    self.form.set(None);
                    self.clear_decisions();
                    self.back_to.set(back_default(new).to_owned());
                    self.msg.set(String::new());
                }
                self.close_unanswerable(old, new);
                self.review.set(review);
            }
        }
        let decides = decision_stage(&new.intent);
        if before.as_ref() != Some(&new) {
            client::keep_place(&["report", "changes"]);
            self.page.set(Some(new));
        }
        if asked {
            self.show_report(decides.as_deref());
        } else if to_top {
            client::scroll_to_top("report");
        }
    }

    /// The questions changed or were answered, or the session runs again: an answer written for
    /// the old ones must not reach the next ones.
    fn close_unanswerable(self, old: &Value, new: &Value) {
        let asked = pending_questions(new);
        if pending_questions(old) != asked {
            self.answers.set(Answers::new());
            self.draft(Form::Answer).set(String::new());
        }
        let gone = match self.form.get_untracked() {
            Some(Form::Answer) => asked.is_none(),
            Some(Form::Reply) => new["runner"]["state"] != "blocked",
            _ => false,
        };
        if gone {
            self.form.set(None);
        }
    }

    fn clear_decisions(self) {
        for form in Form::ALL.iter().filter(|f| f.decides()) {
            self.draft(*form).set(String::new());
        }
    }

    /// Opens the report the decision is about, at its top and focused.
    fn show_report(self, stage: Option<&str>) {
        self.tab.set(IntentTab::Report);
        self.stage
            .set(stage.and_then(|s| STAGES.iter().position(|x| *x == s)));
        next_tick(|| {
            client::show("report");
            client::scroll_to_top("report");
        });
    }

    /// The person looks at the revision that arrived while a text was open. Nothing is sent.
    pub fn review_new_revision(self) {
        let stage = self.intent.with_untracked(decision_stage);
        self.show_report(stage.as_deref());
        self.review.set(Review::Current);
    }

    /// The refresh while CI runs. It never disturbs a person who writes or chooses something.
    pub fn tick(self) {
        let quiet = untrack(|| {
            !self.has_decision_draft() && !self.busy.get() && self.review.get() == Review::Current
        });
        if quiet && !self.is_loading() && !client::overlay_open() {
            self.reload();
        }
    }

    // ---- Acting ----

    /// Posts to a route of the intent. `sent`: the form whose text is in the body, or a decision.
    fn post(self, route: &'static str, body: Value, decided: bool) {
        self.msg.set(String::new());
        self.busy.set(true);
        let path = self.path(route);
        spawn(async move {
            let got = self.session.send("POST", &path, &body).await;
            if self.busy.try_get_untracked().is_none() {
                return; // The person left the page.
            }
            match got {
                Ok(_) => {
                    if decided {
                        self.form.set(None);
                        self.clear_decisions();
                        self.draft(Form::Reply).set(String::new());
                    }
                    self.loader.update_value(|l| l.release = true);
                    return self.reload();
                }
                Err(ApiError::Status(409, b)) if b["error"] == "stale_revision" => {
                    self.review.set(Review::Locked);
                }
                Err(e) => self.msg.set(e.to_string()),
            }
            self.busy.set(false);
        });
    }

    /// Approve or Reject, from a button or a key.
    pub fn decide(self, decision: Decision) {
        let press = untrack(|| {
            let (review, busy) = (self.review.get(), self.busy.get());
            self.intent
                .with(|i| press(decision, i, review, busy, self.form.get()))
        });
        match press {
            Press::Send(route, body) => self.post(route, body, true),
            Press::Open(form) => self.open(form),
            Press::Nothing => {}
        }
    }

    /// The send button of `form`. `SendAnswers` also sends with the form closed: then without its
    /// text, which the person cannot see.
    pub fn send(self, form: Form) {
        let ready = untrack(|| {
            let draft = Draft {
                text: sent_text(form, self.form.get(), self.draft(form).get()),
                to: self.back_to.get(),
                answers: self.picked(),
            };
            let (review, busy) = (self.review.get(), self.busy.get());
            self.intent.with(|i| submit(form, i, &draft, review, busy))
        });
        match ready {
            Ok((route, body)) => self.post(route, body, true),
            Err(why) => {
                self.msg.set(why.to_owned());
                if self.form.get_untracked().is_some() {
                    focus(editor_id(form));
                }
            }
        }
    }

    /// Why the send button of `form` is disabled now, if it is.
    pub fn may_send(self, form: Form) -> bool {
        self.intent
            .with(|i| may_send(form, i, self.review.get(), self.busy.get()).is_ok())
    }

    fn picked(self) -> Vec<(String, Vec<String>, String)> {
        let asked = self.intent.with(pending_questions);
        let answers = self.answers.get();
        let questions = asked.as_ref().and_then(|q| q["questions"].as_array());
        questions
            .into_iter()
            .flatten()
            .map(|q| {
                let id = super::settings::text(&q["id"]);
                let (choices, text) = answers.get(&id).cloned().unwrap_or_default();
                (id, choices, text)
            })
            .collect()
    }

    /// Changes the answer to one question.
    pub fn answer(self, question: String, change: impl FnOnce(&mut Answer)) {
        self.answers
            .update(|a| change(a.entry(question).or_default()));
    }

    /// Opens a form with the focus in its text. The draft written before is still there.
    pub fn open(self, form: Form) {
        self.msg.set(String::new());
        let unwritten = self.draft(form).with_untracked(String::is_empty);
        if form == Form::Back && unwritten {
            let to = self.intent.with_untracked(back_default);
            self.back_to.set(to.to_owned());
        }
        self.form.set(Some(form));
        next_tick(move || focus(editor_id(form)));
        if form == Form::BackCi {
            self.back_to.set("build".to_owned());
            if unwritten {
                self.fill_ci_failure();
            }
        }
    }

    /// Puts the CI failure into the go-back reason; the person reads it and sends it.
    fn fill_ci_failure(self) {
        let stage = self.intent.with_untracked(|i| i["stage"].clone());
        let path = self.path("ci-failure");
        spawn(async move {
            let got = self.session.get(&path).await;
            // The intent moved on, or the form was closed: the note is about something else.
            let still = self.intent.try_with_untracked(|i| i["stage"] == stage) == Some(true)
                && self.form.get_untracked() == Some(Form::BackCi);
            if !still {
                return;
            }
            match got.as_ref().map(|v| v["note"].as_str()) {
                Ok(Some(note)) => self.draft(Form::BackCi).update(|d| {
                    // What was typed meanwhile stays.
                    let typed = d.trim();
                    *d = if typed.is_empty() {
                        note.to_owned()
                    } else {
                        format!("{typed}\n\n{note}")
                    };
                }),
                Ok(None) => self
                    .msg
                    .set("CI is not failing any more; reload to see it.".to_owned()),
                Err(e) => self.msg.set(e.to_string()),
            }
        });
    }

    /// Closes the form; its text stays for the next time. The focus goes back to its button.
    pub fn cancel(self) {
        let Some(form) = self.form.get_untracked() else {
            return;
        };
        self.msg.set(String::new());
        self.form.set(None);
        let opener = match form {
            Form::Override => Act::Approve,
            f => Act::Open(f),
        };
        next_tick(move || client::focus_first_of(&[act_id(opener), MORE_ID]));
    }

    /// What a button of the status panel does.
    pub fn run(self, act: Act) {
        match act {
            Act::Approve => self.decide(Decision::Approve),
            Act::Open(Form::Reject) => self.decide(Decision::Reject),
            Act::Open(form) => self.open(form),
            Act::SendAnswers => self.send(Form::Answer),
            Act::OpenWip => self.wip.set(true),
            Act::OpenPr => {
                self.wip.set(true);
                // The dialog's own button asks first, and lists the result of each repo.
                next_tick(|| client::click("open-pr"));
            }
            Act::CopyCommand => copy_text(&self.approve_command()),
            Act::FollowUp => self.follow_up(),
            Act::Post("pause") => {
                let id = self.id();
                let running = self
                    .intent
                    .with_untracked(|i| i["runner"]["state"] == "running");
                let ask = format!(
                    "Pause {id}? Its running session stops now; Resume queues the stage again."
                );
                if !running || confirm(&ask) {
                    self.post("pause", json!({}), false);
                }
            }
            Act::Post(route) => self.post(route, json!({}), false),
            // A link: `StatusPanel` renders it as one.
            Act::OpenExtensions => {}
        }
    }

    /// The command that decides a gate this hub allows only in a terminal.
    pub fn approve_command(self) -> String {
        let stage = self.intent.with(|i| super::settings::text(&i["stage"]));
        format!("dtech-aidlc approve {} {stage}", self.id())
    }

    /// The command that starts a follow-up of an intent without a task.
    pub fn follow_up_command(self) -> String {
        let id = self.id();
        format!("dtech-aidlc start --parent {id} \"Fix CI failure after {id}\"")
    }

    fn follow_up(self) {
        if !self.intent.with_untracked(|i| i["task"].is_string()) {
            return copy_text(&self.follow_up_command());
        }
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.msg.set(String::new());
        let path = self.path("followup");
        spawn(async move {
            let got = self.session.send("POST", &path, &json!({})).await;
            match got {
                Ok(v) => {
                    let id = v["id"].as_str().map(str::to_owned);
                    self.followed.try_set(id);
                }
                Err(e) => {
                    self.msg.try_set(e.to_string());
                }
            }
            self.busy.try_set(false);
        });
    }

    /// Opens what holds the target of a link to this page, when the address names one.
    pub fn follow_hash(self) {
        for id in [
            "status", "decision", "answer", "report", "changes", "live-log", "wip", "go-back",
        ] {
            let Some(place) = self.intent.with_untracked(|i| holder(id, i)) else {
                continue;
            };
            client::reveal(id, move || match place {
                Holder::Tab(tab) => self.tab.set(tab),
                Holder::Form(form) => {
                    let offered = self
                        .intent
                        .with_untracked(|i| super::format::offers(i, form));
                    if offered && self.form.get_untracked() != Some(form) {
                        self.open(form);
                    }
                }
                Holder::Wip => self.wip.set(true),
                Holder::Page => {}
            });
        }
    }
}

/// The id of the menu button, and of the text field of each form.
pub const MORE_ID: &str = "intent-more";

pub fn editor_id(form: Form) -> &'static str {
    match form {
        Form::Note | Form::Override | Form::Reject => "gate-reason",
        Form::Back | Form::BackCi => "back-reason",
        Form::Reply | Form::Answer => "answer-note",
    }
}

/// The id of an action's button: the focus finds it again after a redraw.
pub fn act_id(act: Act) -> &'static str {
    match act {
        Act::Post("retry") => "act-retry",
        Act::Post("pause") => "act-pause",
        Act::Post("resume") => "act-resume",
        Act::Post("ci") => "act-ci",
        Act::Post(_) => "act-run",
        Act::OpenExtensions => "act-extensions",
        Act::OpenWip | Act::OpenPr => "act-wip",
        Act::CopyCommand => "act-copy",
        Act::FollowUp => "act-follow-up",
        Act::Approve => "act-approve",
        Act::SendAnswers => "act-send",
        Act::Open(Form::Note) => "act-note",
        Act::Open(Form::Override) => "act-override",
        Act::Open(Form::Reject) => "act-reject",
        Act::Open(Form::Back) => "act-back",
        Act::Open(Form::BackCi) => "act-back-ci",
        Act::Open(Form::Reply) => "act-reply",
        Act::Open(Form::Answer) => "act-answer",
    }
}

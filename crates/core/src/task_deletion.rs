//! Deleting a task with the worktrees of all its intents. Intent folders, branches, pull requests
//! and telemetry stay.
//!
//! A person confirms what [`plan`] shows with its code. Unsaved work needs a second confirmation
//! with a code of its own, which only the refusal of [`delete`] gives. Nothing is closed or
//! deleted before every worktree was checked twice, the second time where no program finds it any
//! more. `removal` has the parts that move, check, record and delete the worktrees of one intent.

use crate::ask::{refuse, Refused};
use crate::audit::{self, Scope, Via};
use crate::removal::{self, Found, Left, Mode, OfTask};
use crate::ship::{self, Asked};
use crate::util::{self, Fingerprint};
use crate::worktree::{self, IntentLock, LockError, Places, Survey, Tree};
use crate::{images, intent, runner, task};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

/// What a person confirmed.
#[derive(Debug, Clone, Copy)]
pub struct Confirmed<'a> {
    /// The code of the plan that was shown.
    pub plan: &'a str,
    /// The code of the unsaved work that was shown.
    pub losses: Option<&'a str>,
}

/// Why [`delete`] deleted nothing. `paused` are the intents whose session it stopped before.
#[derive(Debug)]
pub enum Refusal {
    /// The task is not what the plan showed; the new plan is here.
    PlanChanged { plan: Value, paused: Vec<String> },
    /// The second confirmation is needed. `changed`: one was given, and the work changed since.
    UnsavedWork {
        plan: Value,
        losses_code: String,
        changed: bool,
        paused: Vec<String>,
    },
    Other {
        refused: Refused,
        paused: Vec<String>,
        /// The intents that were closed before it failed.
        closed: Vec<String>,
    },
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::Other { refused, .. } => refused.status,
            _ => 409,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Refusal::PlanChanged { .. } => "plan_changed",
            Refusal::UnsavedWork { .. } => "unsaved_work",
            Refusal::Other { refused, .. } => refused.code,
        }
    }

    /// For a person, with what happened to sessions and intents.
    pub fn message(&self) -> String {
        let none = Vec::new();
        let (text, paused, closed) = match self {
            Refusal::PlanChanged { paused, .. } => (
                "The task changed since its plan was shown. Nothing was deleted. Look at the new plan, then confirm it.",
                paused,
                &none,
            ),
            Refusal::UnsavedWork {
                changed: true,
                paused,
                ..
            } => (
                "The unsaved work changed since it was confirmed. Nothing was deleted. Look at it again.",
                paused,
                &none,
            ),
            Refusal::UnsavedWork { paused, .. } => (
                "The task has unsaved work that would be lost. Nothing was deleted. Confirm the loss to delete the task.",
                paused,
                &none,
            ),
            Refusal::Other {
                refused,
                paused,
                closed,
            } => (refused.message.as_str(), paused, closed),
        };
        let mut out = text.to_owned();
        for id in paused {
            out += &format!(" The session of `{id}` was stopped and stays paused.");
            if !closed.contains(id) {
                out += " Resume continues it.";
            }
        }
        if !closed.is_empty() {
            out += &format!(" Already closed: {}.", quoted(closed));
        }
        out
    }

    /// `{error, message, paused}`, plus `plan`, `losses_code` and `changed`, or `closed`.
    pub fn to_json(&self) -> Value {
        let mut out = json!({"error": self.code(), "message": self.message()});
        let paused = match self {
            Refusal::PlanChanged { plan, paused } => {
                out["plan"] = plan.clone();
                paused
            }
            Refusal::UnsavedWork {
                plan,
                losses_code,
                changed,
                paused,
            } => {
                out["plan"] = plan.clone();
                out["losses_code"] = json!(losses_code);
                out["changed"] = json!(changed);
                paused
            }
            Refusal::Other { paused, closed, .. } => {
                out["closed"] = json!(closed);
                paused
            }
        };
        out["paused"] = json!(paused);
        out
    }
}

fn quoted(ids: &[String]) -> String {
    let all: Vec<String> = ids.iter().map(|i| format!("`{i}`")).collect();
    all.join(", ")
}

/// What deleting the task would do: `{id, title, plan, refused, intents: [{id, title, stage,
/// will_close, session, unfinished, worktrees, losses}], images, transcripts}`: how many images and
/// transcripts of sessions that could read them go too. `plan` is the code for [`delete`].
/// Unsaved work is named, but its code is not given. Changes nothing.
pub fn plan(hub: &Path, id: &str) -> Result<Value, Refused> {
    Ok(look(hub, id)?.to_json())
}

/// Deletes the task: closes its open intents, stops their sessions and deletes all worktrees.
/// `{id, deleted, closed, intents, warnings, error?}`. `deleted` is false when something is left;
/// the task stays then, and a later call goes on with it. A refusal has deleted nothing.
pub fn delete(hub: &Path, id: &str, via: Via, confirmed: Confirmed) -> Result<Value, Refusal> {
    let probes = Probes {
        at: &|_, _| {},
        stop_wait: ship::STOP_WAIT,
        approve: &removal::approve_folder,
        record: &|lines| audit::append_all(Scope::Hub(hub), removal::LOG, lines),
    };
    delete_with(hub, id, via, confirmed, &probes)
}

// ---- What is there ----

/// One intent of the task as it is now.
struct Seen {
    id: String,
    title: Value,
    stage: Value,
    /// It is open. One whose state cannot be read is not closed.
    will_close: bool,
    session: bool,
    /// An earlier deletion left something, maybe next to new worktrees.
    unfinished: bool,
    survey: Survey,
    /// The worktrees with unsaved work.
    losses: Vec<Found>,
    /// Its folder is there, in place or moved aside.
    has_folder: bool,
    /// Folders that a person confirmed before: `delete-<ms>`.
    has_left_over: bool,
}

/// The task as it is now.
struct Look {
    task: String,
    title: Value,
    intents: Vec<Seen>,
    /// The first reason for which nothing may be deleted, whatever is confirmed.
    refused: Option<Refused>,
    /// Its images, and the sessions whose transcripts go with them.
    images: usize,
    sessions: usize,
}

fn task_error((status, message): task::Error) -> Refused {
    let code = if status == 404 {
        "no_task"
    } else {
        "task_unavailable"
    };
    refuse(status, code, message)
}

fn look(hub: &Path, id: &str) -> Result<Look, Refused> {
    let t = task::show(hub, id).map_err(task_error)?;
    let mut out = Look {
        task: id.to_owned(),
        title: t["title"].clone(),
        intents: Vec::new(),
        refused: None,
        images: images::of_task(hub, id)?.len(),
        sessions: images::sessions(hub, id)
            .map_err(|m| refuse(500, "task_unavailable", m))?
            .len(),
    };
    for i in intents_of(&t) {
        let (seen, refused) = look_at(hub, &i)?;
        out.intents.push(seen);
        out.refused = out.refused.or(refused);
    }
    Ok(out)
}

/// The intents of a task whose ids can have a folder.
fn intents_of(task: &Value) -> Vec<String> {
    let all = task["intents"].as_array().into_iter().flatten();
    all.filter_map(|i| i.as_str())
        .filter(|i| util::valid_id(i))
        .map(str::to_owned)
        .collect()
}

fn look_at(hub: &Path, id: &str) -> Result<(Seen, Option<Refused>), Refused> {
    let run = runner::load(hub, id).map_err(|m| refuse(500, "runner_unavailable", m))?;
    let st = intent::state(hub, id).ok();
    let stage = st.as_ref().map(intent::current);
    let places = removal::places(hub, id)?;
    let surveyed = worktree::can_put_back(&places)
        .and_then(|()| worktree::base_inside(hub, id))
        .and_then(|()| worktree::survey(hub, id));
    let (survey, refused) = match surveyed {
        Ok(survey) => (survey, None),
        Err(e) => (Survey::default(), Some(e)),
    };
    let has_left_over = !places.deleting().is_empty();
    let has_folder = !worktree::is_absent(&places.live) || !worktree::is_absent(&places.checking);
    Ok((
        Seen {
            id: id.to_owned(),
            title: st.as_ref().map_or(Value::Null, |s| s["title"].clone()),
            stage: json!(stage),
            will_close: stage.is_some_and(|s| !matches!(s, intent::DONE | intent::CLOSED)),
            session: run.is_some_and(|r| r.may_work()),
            unfinished: has_left_over || (!has_folder && !survey.entries.is_empty()),
            losses: losses_of(&places, &survey),
            survey,
            has_folder,
            has_left_over,
        },
        refused,
    ))
}

/// The worktrees with unsaved work. One whose files are in a `delete-<ms>` folder was confirmed
/// before, so it is not asked about again. One whose folder a person deleted is: its commits and
/// its lock are still there.
fn losses_of(places: &Places, survey: &Survey) -> Vec<Found> {
    let deleting = places.deleting();
    let was_confirmed = |t: &Tree| {
        !t.exists
            && deleting
                .iter()
                .any(|d| !worktree::is_absent(&d.join(&t.repo)))
    };
    let trees = survey.trees.iter().map(|t| (t, None));
    let strays = survey.strays.iter().map(|s| (&s.tree, Some(s.kind)));
    let mut out: Vec<Found> = trees
        .chain(strays)
        .filter(|(t, _)| !was_confirmed(t))
        .map(|(t, stray)| removal::inspect(t, stray))
        .filter(|found| !found.is_empty())
        .collect();
    out.sort_by(|a, b| a.repo.cmp(&b.repo));
    out
}

impl Seen {
    /// The worktrees by repo, and whether their folder is there.
    fn worktrees(&self) -> BTreeSet<(String, bool)> {
        let all = self.survey.all();
        all.map(|t| (t.repo.clone(), t.exists)).collect()
    }

    fn to_json(&self) -> Value {
        let mut worktrees: Vec<Value> = Vec::new();
        let trees = self.survey.trees.iter().map(|t| (t, true));
        let strays = self.survey.strays.iter().map(|s| (&s.tree, false));
        for (t, readable) in trees.chain(strays).filter(|(t, _)| t.exists) {
            // For a person only: a list that cannot be made stops nothing.
            let ignored = readable.then(|| removal::ignored(t).ok()).flatten();
            let more = ignored.as_ref().map_or(0, |(_, more)| *more);
            worktrees.push(json!({"repo": t.repo, "path": t.path.display().to_string(),
                "ignored": ignored.map(|(names, _)| names), "ignored_more": more}));
        }
        worktrees.sort_by(|a, b| a["repo"].as_str().cmp(&b["repo"].as_str()));
        let losses: Vec<Value> = self.losses.iter().map(Found::to_json).collect();
        json!({"id": self.id, "title": self.title, "stage": self.stage,
            "will_close": self.will_close, "session": self.session, "unfinished": self.unfinished,
            "worktrees": worktrees, "losses": losses})
    }
}

impl Look {
    /// Covers what the first confirmation is about. Git-ignored files are not part of it: builds
    /// change them all the time.
    fn code(&self) -> String {
        let mut f = Fingerprint::default();
        f.part(self.task.as_bytes());
        for s in self.sorted() {
            f.part(s.id.as_bytes());
            f.part(&[u8::from(s.will_close), u8::from(s.session)]);
            for (repo, exists) in s.worktrees() {
                f.part(repo.as_bytes());
                f.part(&[u8::from(exists)]);
            }
        }
        f.finish()
    }

    /// Covers all unsaved work; `None` when there is none.
    fn losses_code(&self) -> Option<String> {
        let mut f = Fingerprint::default();
        let mut any = false;
        for s in self.sorted() {
            for found in &s.losses {
                any = true;
                for part in [&s.id, &found.repo, &found.code] {
                    f.part(part.as_bytes());
                }
            }
        }
        any.then(|| f.finish())
    }

    fn sorted(&self) -> Vec<&Seen> {
        let mut all: Vec<&Seen> = self.intents.iter().collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        all
    }

    /// The worktrees of every intent.
    fn worktrees(&self) -> Vec<(String, BTreeSet<(String, bool)>)> {
        let all = self.sorted().into_iter();
        all.map(|s| (s.id.clone(), s.worktrees())).collect()
    }

    fn to_json(&self) -> Value {
        let refused = self.refused.as_ref();
        let intents: Vec<Value> = self.intents.iter().map(Seen::to_json).collect();
        json!({"id": self.task, "title": self.title, "plan": self.code(),
            "refused": refused.map(|e| json!({"code": e.code, "message": e.message})),
            "intents": intents, "images": self.images, "transcripts": self.sessions})
    }
}

// ---- The deletion ----

/// The moments at which a test acts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    SessionsStopped,
    FirstCheck,
    /// One intent's worktrees are moved aside.
    Moved,
    SecondCheck,
    /// One intent is closed.
    Closed,
    Recorded,
    /// One intent's worktrees may only be deleted from now on.
    Approved,
    /// One intent's worktrees are deleted; the record of it is still missing.
    Deleted,
    /// All worktrees are deleted, and the task is not marked yet.
    AllDeleted,
}

struct Probes<'a> {
    /// Called after each step, with the intent or the task.
    at: &'a dyn Fn(Step, &str),
    /// How long to wait for the sessions to stop.
    stop_wait: Duration,
    /// Renames a checked folder, after which it may only be deleted.
    approve: &'a dyn Fn(&Places) -> Result<(), Refused>,
    /// Appends lines to the log of removals: all or none.
    record: &'a dyn Fn(&[Value]) -> Result<(), String>,
}

/// Why the deletion stopped before it deleted anything.
enum Stop {
    PlanChanged,
    UnsavedWork,
    Refused(Refused),
}

impl From<Refused> for Stop {
    fn from(e: Refused) -> Stop {
        Stop::Refused(e)
    }
}

/// One deletion at work.
struct Deletion<'a> {
    hub: &'a Path,
    task: &'a str,
    via: Via,
    confirmed: Confirmed<'a>,
    probes: &'a Probes<'a>,
    started_at: String,
    paused: Vec<String>,
    closed: Vec<String>,
}

fn delete_with(
    hub: &Path,
    id: &str,
    via: Via,
    confirmed: Confirmed,
    probes: &Probes,
) -> Result<Value, Refusal> {
    let mut d = Deletion {
        hub,
        task: id,
        via,
        confirmed,
        probes,
        // Before any state is read: an intent that is reopened after this moment is listed again.
        started_at: util::now_iso(),
        paused: Vec::new(),
        closed: Vec::new(),
    };
    // Kept until the answer is complete. A stopped process leaves the folders as they are, so no
    // clean-up depends on this function returning.
    let mut locks = Vec::new();
    match d.run(&mut locks) {
        Ok(done) => Ok(done),
        Err(stop) => Err(d.refusal(stop)),
    }
}

impl Deletion<'_> {
    fn run(&mut self, locks: &mut Vec<IntentLock>) -> Result<Value, Stop> {
        let task = task::show(self.hub, self.task).map_err(task_error)?;
        let mut ids = intents_of(&task);
        // Always in the same order, and never waited for.
        ids.sort();
        for id in &ids {
            locks.push(lock(self.hub, id)?);
        }
        let shown = self.look()?;
        let found: BTreeSet<&String> = shown.intents.iter().map(|s| &s.id).collect();
        if shown.code() != self.confirmed.plan || found != ids.iter().collect() {
            return Err(Stop::PlanChanged);
        }

        self.stop_sessions(&ids)?;
        (self.probes.at)(Step::SessionsStopped, self.task);
        for s in shown
            .intents
            .iter()
            .filter(|s| s.has_folder || s.has_worktrees())
        {
            worktree::put_back(self.hub, &s.id)?;
        }
        let first = self.check(&shown)?;
        (self.probes.at)(Step::FirstCheck, self.task);

        let mut moved = Vec::new();
        let to_delete = match self.up_to_approval(&first, &mut moved) {
            Ok(all) => all,
            Err(stop) => return Err(self.put_all_back(&moved, stop)),
        };
        // From here the deletion only goes forward.
        self.finish(&first, to_delete)
    }

    /// [`look`], refused when a deletion is not allowed at all.
    fn look(&self) -> Result<Look, Stop> {
        let mut now = look(self.hub, self.task)?;
        match now.refused.take() {
            Some(e) => Err(e.into()),
            None => Ok(now),
        }
    }

    /// Looks again: no session may live, the worktrees must be those of `before`, and all unsaved
    /// work confirmed.
    fn check(&self, before: &Look) -> Result<Look, Stop> {
        // Before the files are read, so none changes behind the check. The locks keep the hub from
        // starting a new session.
        for s in &before.intents {
            ship::no_process(self.hub, &s.id)?;
        }
        let now = self.look()?;
        if now.worktrees() != before.worktrees() {
            return Err(Stop::PlanChanged);
        }
        match now.losses_code() {
            Some(code) if self.confirmed.losses != Some(&code) => Err(Stop::UnsavedWork),
            _ => Ok(now),
        }
    }

    fn stop_sessions(&mut self, ids: &[String]) -> Result<(), Stop> {
        let mut working = Vec::new();
        for id in ids {
            match ship::ask_to_stop(self.hub, id)? {
                Asked::Idle => continue,
                Asked::Paused => self.paused.push(id.clone()),
                Asked::Ending => {}
            }
            working.push(id.clone());
        }
        if working.is_empty() {
            return Ok(());
        }
        Ok(ship::wait_stopped(
            self.hub,
            &working,
            self.probes.stop_wait,
        )?)
    }

    /// Moves every folder aside, checks all of them again, closes the open intents, records the
    /// start and approves the folders. `moved` are the intents whose folder an error has to put
    /// back. The answer are the intents with something to delete.
    fn up_to_approval(
        &mut self,
        first: &Look,
        moved: &mut Vec<String>,
    ) -> Result<Vec<ToDelete>, Stop> {
        for s in first.sorted() {
            if !s.has_worktrees() || worktree::is_absent(&removal::places(self.hub, &s.id)?.live) {
                continue;
            }
            let trees: Vec<Tree> = s.survey.all().cloned().collect();
            worktree::move_aside(self.hub, &s.id, &trees)?;
            moved.push(s.id.clone());
            (self.probes.at)(Step::Moved, &s.id);
        }
        let second = self.check(first)?;
        (self.probes.at)(Step::SecondCheck, self.task);

        let reason = format!("task {} was deleted", self.task);
        for s in second.sorted().into_iter().filter(|s| s.will_close) {
            self.close(&s.id, &reason)?;
            (self.probes.at)(Step::Closed, &s.id);
        }

        let mut all = Vec::new();
        for s in second.sorted() {
            all.extend(ToDelete::of(self.hub, s)?);
        }
        let lines: Vec<Value> = all
            .iter()
            .map(|d| self.line(d, "started", d.names.clone()))
            .collect();
        if !lines.is_empty() {
            (self.probes.record)(&lines).map_err(|m| {
                refuse(
                    500,
                    "record_failed",
                    format!(
                        "The deletion of `{}` could not be recorded, so nothing was deleted: {m}.",
                        self.task
                    ),
                )
            })?;
        }
        (self.probes.at)(Step::Recorded, self.task);

        let mut approved: Vec<String> = Vec::new();
        for id in moved.clone() {
            (self.probes.approve)(&removal::places(self.hub, &id)?).map_err(|e| {
                let message = match approved.is_empty() {
                    true => e.message,
                    // They may only be deleted now, so they do not go back.
                    false => format!(
                        "{} The worktrees of {} are already set aside for deletion: the next try deletes them.",
                        e.message,
                        quoted(&approved)
                    ),
                };
                Refused { message, ..e }
            })?;
            moved.retain(|m| *m != id);
            approved.push(id.clone());
            (self.probes.at)(Step::Approved, &id);
        }
        Ok(all)
    }

    fn close(&mut self, id: &str, reason: &str) -> Result<(), Stop> {
        let is_closed = || {
            let now = intent::current_of(self.hub, id);
            now.is_ok_and(|s| matches!(s, intent::DONE | intent::CLOSED))
        };
        if is_closed() {
            return Ok(());
        }
        let via = self.via.as_str();
        match intent::close_via(self.hub, via, id, reason) {
            // It can fail after the state was written.
            Err(m) if !is_closed() => Err(refuse(
                500,
                "close_failed",
                format!("`{id}` could not be closed: {m}. Nothing was deleted."),
            )
            .into()),
            _ => {
                self.closed.push(id.to_owned());
                Ok(())
            }
        }
    }

    fn line(&self, d: &ToDelete, outcome: &str, repos: Vec<Value>) -> Value {
        let of_task = OfTask {
            task: self.task,
            discarded_unsaved: d.discarded_unsaved,
            discarded: &d.discarded,
        };
        let (via, at) = (self.via, &self.started_at);
        removal::record_line(&d.id, outcome, via, at, repos, Some(&of_task))
    }

    /// Deletes what is approved, repo by repo, and marks the task when nothing is left.
    fn finish(&self, first: &Look, all: Vec<ToDelete>) -> Result<Value, Stop> {
        let mut rows = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let mut is_complete = true;
        for d in &all {
            let left: Left = removal::delete_all(
                self.hub,
                &d.id,
                &removal::places(self.hub, &d.id)?,
                Mode::Task,
            );
            (self.probes.at)(Step::Deleted, &d.id);
            let removed = left.removed();
            is_complete &= removed;
            rows.push(left.to_json(&d.id, removed));
            warnings.extend(left.warnings.iter().cloned());
            if let Err(m) =
                (self.probes.record)(&[self.line(d, left.outcome(), left.record_rows())])
            {
                errors.push(format!("The worktrees of `{}` were deleted, but the end of the deletion could not be recorded: {m}. The task stays. Delete it again.", d.id));
            }
        }
        warnings.sort();
        warnings.dedup();
        (self.probes.at)(Step::AllDeleted, self.task);
        let mut deleted = is_complete && errors.is_empty();
        if deleted {
            let seen: Vec<String> = first.intents.iter().map(|s| s.id.clone()).collect();
            match task::mark_deleted(self.hub, self.task, &seen) {
                Ok(added) if added.is_empty() => {}
                Ok(added) => errors.push(format!(
                    "{} was added while the task was deleted. The task stays. Look at its new plan, then delete it again.",
                    quoted(&added)
                )),
                Err((_, m)) => errors.push(format!("{m}. Delete the task again.")),
            }
            deleted = errors.is_empty();
        }
        if deleted {
            // The task is gone; what stays of its images is tried again at the next start.
            let failed = images::forget_task(self.hub, self.task);
            warnings.extend(failed.into_iter().map(|e| {
                format!("Something of the task's images could not be deleted. The hub tries it again at its next start: {e}")
            }));
        }
        let mut out = json!({"id": self.task, "deleted": deleted, "closed": self.closed,
            "intents": rows, "warnings": warnings});
        if !errors.is_empty() {
            out["error"] = json!(errors.join(" "));
        }
        Ok(out)
    }

    /// Puts every folder in `moved` back. When one cannot go back, that is the answer, because a
    /// person has to act on it.
    fn put_all_back(&self, moved: &[String], stop: Stop) -> Stop {
        moved.iter().fold(stop, |stop, id| {
            let places = match removal::places(self.hub, id) {
                Ok(places) => places,
                Err(e) => return e.into(),
            };
            match stop {
                Stop::Refused(e) => removal::undo(self.hub, id, &places, e).into(),
                stop => match worktree::put_back(self.hub, id) {
                    Err(e) if e.code == "put_back_failed" => e.into(),
                    // Only a lock of the hub is left, and the next try releases it.
                    Err(e) => {
                        eprintln!("deletion of {id}: {}", e.message);
                        stop
                    }
                    Ok(()) => stop,
                },
            }
        })
    }

    /// The answer, with a plan read after everything was put back.
    fn refusal(self, stop: Stop) -> Refusal {
        let (paused, closed) = (self.paused, self.closed);
        let refused = match stop {
            Stop::Refused(refused) => refused,
            Stop::PlanChanged | Stop::UnsavedWork => match look(self.hub, self.task) {
                Err(refused) => refused,
                Ok(now) => {
                    let plan = now.to_json();
                    // The work may be gone again by now.
                    let code = now
                        .losses_code()
                        .filter(|_| matches!(stop, Stop::UnsavedWork));
                    return match code {
                        Some(losses_code) => Refusal::UnsavedWork {
                            plan,
                            losses_code,
                            changed: self.confirmed.losses.is_some(),
                            paused,
                        },
                        None => Refusal::PlanChanged { plan, paused },
                    };
                }
            },
        };
        Refusal::Other {
            refused,
            paused,
            closed,
        }
    }
}

impl Seen {
    /// Something is on disk or in git's lists. An empty folder does not count.
    fn has_worktrees(&self) -> bool {
        self.has_left_over || self.survey.all().next().is_some()
    }
}

fn lock(hub: &Path, id: &str) -> Result<IntentLock, Refused> {
    worktree::lock(hub, id).map_err(|e| match e {
        LockError::Busy => refuse(
            409,
            "busy",
            format!("The files of `{id}` are in use by another deletion, a save or a session start. Nothing was deleted. Try again in a few seconds."),
        ),
        LockError::Io(m) => refuse(500, "lock_failed", m),
    })
}

/// An intent whose worktrees are deleted and recorded.
struct ToDelete {
    id: String,
    /// `{name, removed: false}` per repo.
    names: Vec<Value>,
    discarded_unsaved: bool,
    discarded: Vec<Value>,
}

impl ToDelete {
    /// `None` for an intent that has nothing to delete and no unfinished record: it gets no record
    /// and stays on Monitor's list.
    fn of(hub: &Path, s: &Seen) -> Result<Option<ToDelete>, Refused> {
        let lines = audit::lines(Scope::Hub(hub), removal::LOG)
            .map_err(|m| refuse(500, "record_failed", m))?;
        let last = lines.into_iter().rev().find(|l| l["id"] == s.id.as_str());
        let unfinished = last.filter(|l| l["outcome"] != "removed");
        let places = removal::places(hub, &s.id)?;
        if !s.has_worktrees() && unfinished.is_none() {
            return Ok(None);
        }
        let mut names: BTreeSet<String> = s.worktrees().into_iter().map(|(n, _)| n).collect();
        names.extend(places.deleting().iter().flat_map(|d| worktree::names_in(d)));
        let mut discarded: Vec<Value> = s.losses.iter().map(Found::counts).collect();
        // What an earlier try had approved is deleted now: its loss was confirmed then.
        let earlier = unfinished.filter(|l| s.has_left_over && l["discarded_unsaved"] == true);
        if let Some(rows) = earlier.as_ref().and_then(|l| l["discarded"].as_array()) {
            discarded.extend(rows.iter().cloned());
        }
        Ok(Some(ToDelete {
            id: s.id.clone(),
            names: names
                .iter()
                .map(|n| json!({"name": n, "removed": false}))
                .collect(),
            discarded_unsaved: !discarded.is_empty(),
            discarded,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::removal::tests::{base, ignore, init_repo, snapshot, text, worktree_list, write};
    use crate::worktree::tests::{break_clone, github_url, no_maintenance, sh};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    const TASK: &str = "t-0001";

    /// A hub whose task `t-0001` has the open intent `x` and the finished intent `y`, each with
    /// clean worktrees of `a` and `b`.
    fn hub(name: &str) -> PathBuf {
        let hub = intent::tests::at_build(&format!("td-{name}"));
        intent::tests::set_bases(&hub);
        let t = task::new(&hub, "Old idea", "", task::TaskType::Feature, vec![]).unwrap();
        assert_eq!(t["id"], TASK);
        add(&hub, "y", TASK, true);
        change_state(&hub, "x", |st| st["task"] = json!(TASK));
        hub
    }

    /// Writes the intents into the task, which else only finds them by their states.
    fn link(hub: &Path) {
        let mut t = task::load(hub, TASK).unwrap();
        t["intents"] = json!(["x", "y"]);
        let args = [crate::db::key(hub), TASK.to_owned(), t.to_string()];
        let c = crate::db::open_default().unwrap();
        let update = "UPDATE tasks SET json = ?3 WHERE hub = ?1 AND id = ?2";
        assert_eq!(c.execute(update, args).unwrap(), 1);
    }

    fn change_state(hub: &Path, id: &str, f: impl FnOnce(&mut Value)) {
        let mut st = intent::state(hub, id).unwrap();
        f(&mut st);
        write_state(hub, id, &st.to_string());
    }

    fn write_state(hub: &Path, id: &str, text: &str) {
        write(intent::intent_dir(hub, id).join("state.json"), text);
    }

    /// An intent like `x`, with worktrees of its own.
    fn add(hub: &Path, id: &str, task: &str, finished: bool) {
        without_worktrees(hub, id, task, finished);
        let st = intent::state(hub, id).unwrap();
        let frozen = worktree::frozen(hub, &st).unwrap();
        let url = github_url(hub.parent().unwrap());
        worktree::prepare(hub, id, &frozen, &url, &no_maintenance()).unwrap();
    }

    fn without_worktrees(hub: &Path, id: &str, task: &str, finished: bool) {
        let mut st = intent::state(hub, "x").unwrap();
        st["id"] = json!(id);
        st["title"] = json!(id.to_uppercase());
        st["task"] = json!(task);
        for s in crate::stages::STAGES {
            if finished {
                st["stages"][s.id] = json!({"status": "approved"});
            }
        }
        write_state(hub, id, &st.to_string());
    }

    fn wt(hub: &Path, id: &str, repo: &str) -> PathBuf {
        hub.join(".dtech-aidlc/worktrees").join(id).join(repo)
    }

    fn trash(hub: &Path, id: &str) -> PathBuf {
        hub.join(".dtech-aidlc/worktrees/.trash").join(id)
    }

    fn code(hub: &Path) -> String {
        let p = plan(hub, TASK).unwrap();
        assert_eq!(p["refused"], Value::Null, "{p}");
        p["plan"].as_str().unwrap().to_owned()
    }

    fn probes<'a>(
        at: &'a dyn Fn(Step, &str),
        record: &'a dyn Fn(&[Value]) -> Result<(), String>,
    ) -> Probes<'a> {
        Probes {
            at,
            stop_wait: Duration::from_secs(20),
            approve: &removal::approve_folder,
            record,
        }
    }

    /// `delete` with `act` after each step.
    fn delete_while(
        hub: &Path,
        plan: &str,
        losses: Option<&str>,
        act: &dyn Fn(Step, &str),
    ) -> Result<Value, Refusal> {
        let record = |lines: &[Value]| audit::append_all(Scope::Hub(hub), removal::LOG, lines);
        delete_with(
            hub,
            TASK,
            Via::Cli,
            Confirmed { plan, losses },
            &probes(act, &record),
        )
    }

    /// The first confirmation, of the plan as it is now.
    fn first(hub: &Path) -> Result<Value, Refusal> {
        delete_while(hub, &code(hub), None, &|_, _| {})
    }

    /// The codes of the second confirmation, and the losses it shows.
    fn unsaved(r: Result<Value, Refusal>) -> (String, String, bool, Value) {
        match r {
            Err(Refusal::UnsavedWork {
                plan,
                losses_code,
                changed,
                ..
            }) => {
                let shown = plan["intents"].clone();
                (
                    plan["plan"].as_str().unwrap().to_owned(),
                    losses_code,
                    changed,
                    shown,
                )
            }
            other => panic!("no unsaved work: {other:?}"),
        }
    }

    fn other(r: Result<Value, Refusal>) -> (Refused, Vec<String>, Vec<String>) {
        match r {
            Err(Refusal::Other {
                refused,
                paused,
                closed,
            }) => (refused, paused, closed),
            r => panic!("not refused: {r:?}"),
        }
    }

    /// Everything a refusal must not change.
    type Standing = (BTreeMap<String, Vec<u8>>, Vec<String>, Vec<Value>, Value);

    fn standing(hub: &Path) -> Standing {
        let mut files = snapshot(&hub.join(".dtech-aidlc/worktrees"));
        files.retain(|path, _| !path.starts_with(".trash"));
        let lists = ["a", "b"].map(|n| {
            let git = base(hub, n);
            match git.join(".git/HEAD").is_file() {
                true => worktree_list(hub, n),
                false => String::new(),
            }
        });
        let states = ["x", "y"].map(|i| intent::state(hub, i).unwrap_or_default());
        (
            files,
            lists.to_vec(),
            states.to_vec(),
            task::load(hub, TASK).unwrap(),
        )
    }

    /// Both confirmations; the first alone deletes nothing.
    fn delete_confirmed(hub: &Path) -> Value {
        let before = standing(hub);
        let (plan, losses, changed, _) = unsaved(first(hub));
        assert!(!changed);
        assert!(before == standing(hub), "the first step changed something");
        let done = delete_while(hub, &plan, Some(&losses), &|_, _| {}).unwrap();
        assert_deleted(hub, &done);
        done
    }

    fn assert_deleted(hub: &Path, done: &Value) {
        assert_eq!(done["deleted"], true, "{done}");
        assert_eq!(task::load(hub, TASK).unwrap_err().0, 404);
        for id in ["x", "y"] {
            assert!(!wt(hub, id, "").exists() && !trash(hub, id).exists());
        }
        for name in ["a", "b"] {
            if base(hub, name).join(".git/HEAD").is_file() {
                let list = worktree_list(hub, name);
                assert!(
                    !list.contains("worktrees/x/") && !list.contains("worktrees/y/"),
                    "{list}"
                );
            }
        }
    }

    fn log(hub: &Path) -> Vec<Value> {
        audit::lines(Scope::Hub(hub), removal::LOG).unwrap()
    }

    fn outcomes(hub: &Path) -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let rows = log(hub);
        rows.iter()
            .map(|l| (text(&l["id"]), text(&l["outcome"])))
            .collect()
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
        all.iter().map(own).collect()
    }

    // ---- The plan ----

    /// AC3, AC43
    #[test]
    fn plan_names_intents_worktrees_and_ignored_files() {
        let hub = hub("plan");
        ignore(&hub, "target/\n.env\n");
        write(wt(&hub, "x", "a").join(".env"), "KEY=1");
        write(wt(&hub, "x", "a").join("target/app"), "bin");
        let before = standing(&hub);
        let p = plan(&hub, TASK).unwrap();
        assert!(before == standing(&hub));
        assert!(!trash(&hub, "x").parent().unwrap().exists(), "no lock");
        assert_eq!((&p["id"], &p["title"]), (&json!(TASK), &json!("Old idea")));
        assert_eq!(p["refused"], Value::Null);
        let row = |repo: &str, ignored: Value| {
            json!({"repo": repo, "path": wt(&hub, "x", repo).display().to_string(),
                "ignored": ignored, "ignored_more": 0})
        };
        let x = p["intents"].as_array().unwrap().iter();
        let x = x.clone().find(|i| i["id"] == "x").unwrap();
        assert_eq!(
            x,
            &json!({"id": "x", "title": "X", "stage": "build", "will_close": true,
                "session": false, "unfinished": false, "losses": [],
                "worktrees": [row("a", json!([".env", "target/"])), row("b", json!([]))]})
        );
        let y = p["intents"].as_array().unwrap().iter();
        let y = y.clone().find(|i| i["id"] == "y").unwrap();
        assert_eq!(
            (&y["will_close"], &y["stage"]),
            (&json!(false), &json!("done"))
        );
        // A build does not change the code.
        let code = p["plan"].clone();
        write(wt(&hub, "x", "a").join("target/more"), "bin");
        write(wt(&hub, "x", "b").join(".env"), "bin");
        assert_eq!(plan(&hub, TASK).unwrap()["plan"], code);
        assert_eq!(plan(&hub, "t-0099").unwrap_err().status, 404);
    }

    #[test]
    fn plan_names_unsaved_work_but_not_its_code() {
        let hub = hub("plan-losses");
        write(wt(&hub, "y", "b").join("notes.txt"), "mine");
        let p = plan(&hub, TASK).unwrap();
        let (_, losses, _, shown) = unsaved(first(&hub));
        assert_eq!(shown, p["intents"]);
        assert!(p.to_string().contains("notes.txt"));
        assert!(!p.to_string().contains(&losses), "{p}");
    }

    /// Every kind of worktree that git cannot check has a plan. A local `.env` is still named
    /// where git can list it.
    #[test]
    fn plan_of_unlistable_worktrees_is_no_error() {
        for (name, make) in unlistable() {
            let hub = hub("plan-unlistable");
            ignore(&hub, ".env\nscratch/\n");
            write(wt(&hub, "x", "a").join(".env"), "KEY=1");
            make(&hub);
            let p = plan(&hub, TASK).unwrap();
            assert_eq!(p["refused"], Value::Null, "{name}");
            let intents = p["intents"].as_array().unwrap();
            let x = intents.iter().find(|i| i["id"] == "x").unwrap();
            let ignored = &x["worktrees"][0]["ignored"];
            if matches!(name, "clone_unreadable" | "not_a_worktree") {
                assert_eq!(*ignored, Value::Null, "{name}");
            } else {
                let names = ignored.as_array().unwrap();
                assert!(names.contains(&json!(".env")), "{name}: {ignored}");
            }
        }
    }

    #[test]
    fn plan_with_an_unreadable_state_still_has_the_worktrees() {
        let hub = hub("plan-unreadable");
        link(&hub);
        write_state(&hub, "y", "{");
        let p = plan(&hub, TASK).unwrap();
        let y = &p["intents"][1];
        assert_eq!(
            (&y["title"], &y["stage"], &y["will_close"]),
            (&Value::Null, &Value::Null, &json!(false))
        );
        assert_eq!(y["worktrees"].as_array().unwrap().len(), 2);
        let done = first(&hub).unwrap();
        assert_eq!(done["closed"], json!(["x"]));
        assert_deleted(&hub, &done);
    }

    // ---- No unsaved work ----

    /// AC1, AC5, AC28
    #[test]
    fn delete_removes_every_worktree_and_closes_open_intents() {
        let hub = hub("clean");
        let done = first(&hub).unwrap();
        assert_deleted(&hub, &done);
        assert_eq!(
            done,
            json!({"id": TASK, "deleted": true, "closed": ["x"], "warnings": [], "intents": [
                {"id": "x", "removed": true, "repos": [
                    {"name": "a", "removed": true}, {"name": "b", "removed": true}]},
                {"id": "y", "removed": true, "repos": [
                    {"name": "a", "removed": true}, {"name": "b", "removed": true}]}]})
        );
        let st = intent::state(&hub, "x").unwrap();
        assert_eq!(st["closed"]["reason"], "task t-0001 was deleted");
        let last = st["history"].as_array().unwrap().last().unwrap();
        assert_eq!(
            (&last["action"], &last["via"]),
            (&json!("close"), &json!("cli"))
        );
        assert_eq!(
            outcomes(&hub),
            pairs(&[
                ("x", "started"),
                ("y", "started"),
                ("x", "removed"),
                ("y", "removed")
            ])
        );
        for l in log(&hub) {
            assert_eq!(
                (&l["task"], &l["discarded_unsaved"], &l["discarded"]),
                (&json!(TASK), &json!(false), &json!([]))
            );
            assert_eq!((&l["by"], &l["via"]), (&json!(util::who()), &json!("cli")));
            assert!(l["at"].as_str().unwrap() >= l["started_at"].as_str().unwrap());
        }
        assert_eq!(removal::hidden(&hub).unwrap(), ["x", "y"]);
    }

    fn events(hub: &Path) -> Vec<Value> {
        let c = crate::db::open_default().unwrap();
        let mut st = c
            .prepare("SELECT json FROM events WHERE root = ?1 ORDER BY id")
            .unwrap();
        let rows = st
            .query_map([crate::db::key(hub)], |r| r.get::<_, String>(0))
            .unwrap();
        rows.map(|r| serde_json::from_str(&r.unwrap()).unwrap())
            .collect()
    }

    /// AC2
    #[test]
    fn delete_keeps_everything_else() {
        let hub = hub("keeps");
        task::new(&hub, "Other", "", task::TaskType::Bug, vec![]).unwrap();
        add(&hub, "z", "t-0002", false);
        let a = wt(&hub, "x", "a");
        sh(&a, &["commit", "-q", "--allow-empty", "-m", "never pushed"]);
        let event = json!({"event": "brief.read", "trace_id": "x"});
        crate::telemetry::record(&hub, event.as_object().unwrap().clone());
        let kept = || {
            let mut folders = snapshot(&intent::intents_dir(&hub));
            folders.remove("x/state.json");
            let remotes = hub.parent().unwrap().join("remotes/acme");
            let refs: Vec<String> = ["a", "b"]
                .iter()
                .flat_map(|n| [base(&hub, n), remotes.join(format!("{n}.git"))])
                .map(|dir| sh(&dir, &["show-ref"]))
                .collect();
            let z = snapshot(&hub.join(".dtech-aidlc/worktrees/z"));
            (folders, refs, z, task::load(&hub, "t-0002").unwrap())
        };
        let (before, told) = (kept(), events(&hub));
        let done = first(&hub).unwrap();
        assert_deleted(&hub, &done);
        assert!(before == kept());
        assert!(worktree_list(&hub, "a").contains("worktrees/z/a"));
        assert!(!worktree_list(&hub, "a").contains("locked"));
        let now = events(&hub);
        assert_eq!(now[..told.len()], told[..]);
        let added: Vec<_> = now[told.len()..]
            .iter()
            .map(|e| (&e["event"], &e["trace_id"]))
            .collect();
        assert_eq!(added, [(&json!("intent.closed"), &json!("x"))]);
    }

    /// AC8
    #[test]
    fn mark_without_an_edit_needs_no_second_confirmation() {
        let hub = hub("marks");
        for (id, mark) in [("x", "--skip-worktree"), ("y", "--assume-unchanged")] {
            sh(&wt(&hub, id, "a"), &["update-index", mark, "README.md"]);
            sh(&wt(&hub, id, "b"), &["update-index", mark, "README.md"]);
            std::fs::remove_file(wt(&hub, id, "b").join("README.md")).unwrap();
        }
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    /// AC13: whatever is confirmed. The placements themselves are tested in `worktree`.
    #[test]
    fn clone_inside_a_worktree_is_never_deleted() {
        let deep = |hub: &Path| wt(hub, "x", "a").join("vendor/c");
        let direct = |hub: &Path| wt(hub, "x", "c");
        type Place<'a> = &'a dyn Fn(&Path) -> PathBuf;
        let cases: [(&str, Place); 5] = [
            ("deep", &deep),
            ("direct", &direct),
            ("broken", &direct),
            ("checking", &direct),
            ("link", &direct),
        ];
        for (name, place) in cases {
            let hub = hub(&format!("inside-{name}"));
            let at = place(&hub);
            let named = at.clone();
            #[cfg(unix)]
            let named = if name == "link" {
                let link = hub.parent().unwrap().join("link");
                std::os::unix::fs::symlink(&at, &link).unwrap();
                link
            } else {
                named
            };
            let plan_before = code(&hub);
            let file = crate::repos::path(&hub);
            let mut v: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            let row = json!({"name": "c", "github": "acme/c", "path": text(&named)});
            v["repos"].as_array_mut().unwrap().push(row);
            write(file, &v.to_string());
            sh(&hub, &["clone", "-q", &text(&base(&hub, "a")), &text(&at)]);
            sh(&at, &["branch", "only-here"]);
            if name == "broken" {
                std::fs::remove_file(at.join(".git/HEAD")).unwrap();
            }
            if name == "checking" {
                std::fs::create_dir_all(trash(&hub, "x")).unwrap();
                std::fs::rename(wt(&hub, "x", ""), trash(&hub, "x").join("checking")).unwrap();
            }
            let before = snapshot(&hub.join(".dtech-aidlc/worktrees"));
            let p = plan(&hub, TASK).unwrap();
            assert_eq!(p["refused"]["code"], "base_clone_inside", "{name}: {p}");
            let new = p["plan"].as_str().unwrap();
            for (plan, losses) in [(&*plan_before, None), (new, None), (new, Some("any"))] {
                let (e, _, closed) = other(delete_while(&hub, plan, losses, &|_, _| {}));
                assert_eq!((e.status, e.code), (409, "base_clone_inside"), "{name}");
                assert!(closed.is_empty());
            }
            let mut after = snapshot(&hub.join(".dtech-aidlc/worktrees"));
            after.retain(|p, _| before.contains_key(p));
            assert!(before == after, "{name}");
        }
    }

    /// AC17
    #[test]
    fn change_after_the_plan_needs_a_new_one() {
        let hub = hub("changed");
        let shown = code(&hub);
        let changed = |shown: &str| {
            let before = standing(&hub);
            let r = delete_while(&hub, shown, None, &|_, _| {});
            assert!(before == standing(&hub));
            assert!(log(&hub).is_empty());
            match r {
                Err(Refusal::PlanChanged { plan, paused }) => {
                    assert!(paused.is_empty());
                    plan
                }
                r => panic!("{r:?}"),
            }
        };
        assert_eq!(changed("wrong")["plan"], shown.as_str());
        without_worktrees(&hub, "new", TASK, false);
        let p = changed(&shown);
        assert!(p.to_string().contains("\"new\""), "{p}");
        // A worktree more, and one less.
        let shown = p["plan"].as_str().unwrap().to_owned();
        let at = text(&wt(&hub, "new", "a"));
        let args = ["worktree", "add", "-q", "-b", "aidlc/new", &at];
        sh(&base(&hub, "a"), &args);
        let shown = changed(&shown)["plan"].as_str().unwrap().to_owned();
        sh(&base(&hub, "a"), &["worktree", "remove", &at]);
        let shown = changed(&shown)["plan"].as_str().unwrap().to_owned();
        // One that appears between the two checks.
        let r = delete_while(&hub, &shown, None, &|step, _| {
            if step == Step::FirstCheck {
                sh(
                    &base(&hub, "a"),
                    &["worktree", "add", "-q", &at, "aidlc/new"],
                );
            }
        });
        assert!(matches!(r, Err(Refusal::PlanChanged { .. })), "{r:?}");
        assert!(wt(&hub, "new", "a").is_dir() && wt(&hub, "x", "a").is_dir());
        let done = first(&hub).unwrap();
        assert_eq!(done["closed"], json!(["new", "x"]));
        assert_deleted(&hub, &done);
    }

    /// AC20
    #[test]
    fn task_without_worktrees_is_deleted_with_one_confirmation() {
        let hub = hub("empty");
        for id in ["x", "y"] {
            for repo in ["a", "b"] {
                let at = text(&wt(&hub, id, repo));
                sh(&base(&hub, repo), &["worktree", "remove", &at]);
            }
        }
        // Also with a clone that git cannot read, and with an unreadable list of repos.
        break_clone(&base(&hub, "b"), "HEAD");
        let done = first(&hub).unwrap();
        assert_eq!(
            (&done["deleted"], &done["intents"]),
            (&json!(true), &json!([]))
        );
        assert!(
            log(&hub).is_empty(),
            "nothing was deleted, so nothing is recorded"
        );
        assert!(removal::hidden(&hub).unwrap().is_empty());

        for list in [None, Some("{")] {
            let id = task::new(&hub, "Empty", "", task::TaskType::Bug, vec![]).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            if let Some(text) = list {
                write(crate::repos::path(&hub), text);
            }
            let plan = plan(&hub, &id).unwrap()["plan"]
                .as_str()
                .unwrap()
                .to_owned();
            let confirmed = Confirmed {
                plan: &plan,
                losses: None,
            };
            let done = delete(&hub, &id, Via::Board, confirmed).unwrap();
            assert_eq!(done["deleted"], true);
            assert_eq!(task::load(&hub, &id).unwrap_err().0, 404);
        }
    }

    /// AC20: the clone of another repo is broken.
    #[test]
    fn unrelated_broken_clone_asks_for_nothing_more() {
        let hub = hub("unrelated");
        let file = crate::repos::path(&hub);
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let row = json!({"name": "c", "github": "acme/c"});
        v["repos"].as_array_mut().unwrap().push(row);
        write(file, &v.to_string());
        write(base(&hub, "c").join(".git/config"), "");
        let done = first(&hub).unwrap();
        assert_deleted(&hub, &done);
        assert_eq!(done["warnings"].as_array().unwrap().len(), 1, "{done}");
    }

    /// AC43
    #[test]
    fn intent_without_worktrees_gets_no_record() {
        let hub = hub("norecord");
        without_worktrees(&hub, "new", TASK, true);
        assert_deleted(&hub, &first(&hub).unwrap());
        assert!(outcomes(&hub).iter().all(|(id, _)| id != "new"));
        assert_eq!(removal::hidden(&hub).unwrap(), ["x", "y"]);
    }

    /// AC28: without a record of the start nothing is deleted.
    #[test]
    fn failed_start_record_puts_everything_back() {
        let hub = hub("nostart");
        let mut before = standing(&hub);
        let fails = |_: &[Value]| Err("disk full".to_owned());
        let shown = code(&hub);
        let confirmed = Confirmed {
            plan: &shown,
            losses: None,
        };
        let r = delete_with(&hub, TASK, Via::Cli, confirmed, &probes(&|_, _| {}, &fails));
        let (e, _, closed) = other(r);
        assert_eq!((e.status, e.code), (500, "record_failed"), "{}", e.message);
        // The open intent is closed by now, and the answer says so.
        assert_eq!(closed, ["x"]);
        assert_eq!(intent::current_of(&hub, "x"), Ok(intent::CLOSED));
        before.2[0] = intent::state(&hub, "x").unwrap();
        assert!(before == standing(&hub));
        assert!(log(&hub).is_empty() && !trash(&hub, "x").exists());
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    #[test]
    fn busy_intent_refuses_and_keeps_every_other_lock_free() {
        let hub = hub("busy");
        let shown = code(&hub);
        let held = worktree::lock(&hub, "y").ok().unwrap();
        let (e, _, _) = other(delete_while(&hub, &shown, None, &|_, _| {}));
        assert_eq!((e.status, e.code), (409, "busy"));
        worktree::lock(&hub, "x").ok().unwrap();
        drop(held);
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    // ---- Unsaved work ----

    type Make = fn(&Path);

    fn add_submodule(hub: &Path) -> PathBuf {
        crate::removal::tests::add_submodule_to(hub, &wt(hub, "x", "a"))
    }

    fn lock_by_hand(clone: &Path, at: &Path) {
        let args = ["worktree", "lock", "--reason", "on a usb disk", &text(at)];
        sh(clone, &args);
    }

    fn nest(hub: &Path) -> PathBuf {
        let inner = wt(hub, "x", "a").join("inner");
        let args = ["worktree", "add", "-q", "-b", "inner", &text(&inner)];
        sh(&base(hub, "b"), &args);
        inner
    }

    /// Every reason for which the loss in worktree `a` of `x` cannot be listed.
    fn unlistable() -> [(&'static str, Make); 8] {
        [
            ("locked", |h| {
                lock_by_hand(&base(h, "a"), &wt(h, "x", "a"));
            }),
            ("nested_worktree", |h| {
                nest(h);
            }),
            ("nested_worktree locked", |h| {
                let inner = nest(h);
                lock_by_hand(&base(h, "b"), &inner);
            }),
            ("submodule", |h| {
                add_submodule(h);
                write(wt(h, "x", "a").join("README.md"), "changed outside\n");
            }),
            ("submodule removed", |h| {
                add_submodule(h);
                let a = wt(h, "x", "a");
                sh(&a, &["submodule", "deinit", "-q", "-f", "sub"]);
            }),
            ("git_repository", |h| {
                init_repo(&wt(h, "x", "a").join("inner"));
            }),
            ("not_a_worktree", |h| {
                std::fs::remove_file(wt(h, "x", "a").join(".git")).unwrap();
            }),
            ("clone_unreadable", |h| break_clone(&base(h, "a"), "HEAD")),
        ]
    }

    fn losses_of_x(shown: &Value) -> Value {
        let all = shown.as_array().unwrap();
        all.iter().find(|i| i["id"] == "x").unwrap()["losses"].clone()
    }

    /// AC6, AC7
    #[test]
    fn unsaved_work_needs_its_own_confirmation() {
        let cases: [(&str, Make); 5] = [
            ("README.md", |h| {
                write(wt(h, "x", "b").join("README.md"), "changed\n");
            }),
            ("notes.txt", |h| {
                write(wt(h, "x", "b").join("notes.txt"), "mine");
            }),
            ("skip-worktree", |h| {
                let b = wt(h, "x", "b");
                sh(&b, &["update-index", "--skip-worktree", "README.md"]);
                write(b.join("README.md"), "changed\n");
            }),
            ("assume-unchanged", |h| {
                let b = wt(h, "x", "b");
                sh(&b, &["update-index", "--assume-unchanged", "README.md"]);
                write(b.join("README.md"), "changed\n");
            }),
            ("A loose end", |h| {
                let b = wt(h, "x", "b");
                sh(&b, &["checkout", "-q", "--detach"]);
                sh(&b, &["commit", "-q", "--allow-empty", "-m", "A loose end"]);
            }),
        ];
        for (name, make) in cases {
            let hub = hub("unsaved");
            make(&hub);
            let (_, _, _, shown) = unsaved(first(&hub));
            let losses = losses_of_x(&shown);
            assert_eq!(losses.as_array().unwrap().len(), 1, "{name}: {losses}");
            assert_eq!(losses[0]["repo"], "b");
            assert_eq!(losses[0]["unlistable"], Value::Null);
            assert!(losses.to_string().contains(name), "{name}: {losses}");
            let done = delete_confirmed(&hub);
            assert_eq!(done["closed"], json!(["x"]));
            // AC28: the record says that work was discarded, and names no file.
            let lines = log(&hub);
            for l in &lines {
                assert_eq!(l["discarded_unsaved"], l["id"] == "x", "{l}");
            }
            assert_eq!(lines[0]["discarded"][0]["name"], "b");
            assert!(!json!(lines).to_string().contains("README.md"));
        }
    }

    /// The close entry names the repos with commits that are not on the remote, although the
    /// worktrees are moved aside when it is written. Files that were not committed are counted in
    /// the record of the deletion.
    #[test]
    fn close_entry_and_record_name_what_is_not_pushed() {
        let hub = hub("unpushed");
        let a = wt(&hub, "x", "a");
        sh(&a, &["commit", "-q", "--allow-empty", "-m", "never pushed"]);
        write(wt(&hub, "x", "b").join("notes.txt"), "mine");
        delete_confirmed(&hub);
        let st = intent::state(&hub, "x").unwrap();
        assert_eq!(st["closed"]["unpushed"], json!(["a"]));
        assert_eq!(
            log(&hub)[0]["discarded"],
            json!([{"name": "b", "files": 1, "hidden_files": 0, "commits": 0, "unlistable": []}])
        );
    }

    /// AC11
    #[test]
    fn unlistable_worktree_is_deleted_after_the_second_confirmation() {
        for (name, make) in unlistable() {
            let hub = hub("unlistable");
            make(&hub);
            let (_, _, _, shown) = unsaved(first(&hub));
            let losses = losses_of_x(&shown);
            let reason = name.split(' ').next().unwrap();
            assert_eq!(losses[0]["repo"], "a", "{name}");
            assert_eq!(losses[0]["unlistable"][0]["reason"], reason, "{name}");
            if name.contains("locked") {
                assert!(losses.to_string().contains("on a usb disk"), "{losses}");
            }
            let done = delete_confirmed(&hub);
            let warned = !done["warnings"].as_array().unwrap().is_empty();
            assert_eq!(warned, name == "clone_unreadable", "{name}: {done}");
            // The branches stay.
            if name != "clone_unreadable" {
                sh(
                    &base(&hub, "a"),
                    &["rev-parse", "-q", "--verify", "aidlc/x"],
                );
            }
            if reason == "nested_worktree" {
                assert!(!worktree_list(&hub, "b").contains("inner\n"));
                sh(&base(&hub, "b"), &["rev-parse", "-q", "--verify", "inner"]);
            }
        }
    }

    /// AC12
    #[cfg(unix)]
    #[test]
    fn link_in_place_of_a_worktree_goes_and_its_target_stays() {
        let hub = hub("link");
        let outside = hub.parent().unwrap().join("outside");
        std::fs::rename(wt(&hub, "x", "a"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, wt(&hub, "x", "a")).unwrap();
        write(wt(&hub, "x", "loose.txt"), "mine");
        let kept = snapshot(&outside);
        let (_, _, _, shown) = unsaved(first(&hub));
        let losses = losses_of_x(&shown);
        for i in 0..2 {
            assert_eq!(losses[i]["unlistable"][0]["reason"], "link_or_file");
        }
        delete_confirmed(&hub);
        assert!(kept == snapshot(&outside));
    }

    /// AC12, AC19: the hub's own lock on the entry of a link goes with every put-back, so a new try
    /// is not refused by it.
    #[cfg(unix)]
    #[test]
    fn link_in_place_of_a_worktree_is_deleted_by_a_retry() {
        for at in [Step::Moved, Step::SecondCheck] {
            let hub = hub("link-retry");
            let outside = hub.parent().unwrap().join("outside");
            std::fs::rename(wt(&hub, "x", "a"), &outside).unwrap();
            std::os::unix::fs::symlink(&outside, wt(&hub, "x", "a")).unwrap();
            let kept = snapshot(&outside);
            if at == Step::Moved {
                stop_at(&hub, true, (at, "x"));
            } else {
                // The second check differs.
                let (plan, losses, _, _) = unsaved(first(&hub));
                let r = delete_while(&hub, &plan, Some(&losses), &|step, _| {
                    if step == Step::FirstCheck {
                        write(wt(&hub, "x", "b").join("late.txt"), "late");
                    }
                });
                assert!(unsaved(r).2);
            }
            let (plan, losses, _, _) = unsaved(first(&hub));
            let list = sh(&base(&hub, "a"), &["worktree", "list", "--porcelain"]);
            assert!(!list.contains("locked"), "{at:?}: {list}");
            let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
            assert_deleted(&hub, &done);
            assert!(kept == snapshot(&outside), "{at:?}");
        }
    }

    /// R3: a name that cannot be shown cannot be confirmed either, so nothing moves.
    #[cfg(target_os = "linux")]
    #[test]
    fn entry_with_an_unreadable_name_refuses_before_the_move() {
        use std::os::unix::ffi::OsStrExt;
        let hub = hub("odd-name");
        let name = std::ffi::OsStr::from_bytes(b"notes-\xff");
        let odd = wt(&hub, "x", "").join(name);
        let shown = code(&hub);
        std::fs::write(&odd, "mine").unwrap();
        let p = plan(&hub, TASK).unwrap();
        assert_eq!(p["refused"]["code"], "not_a_worktree", "{p}");
        let moved = |step: Step, _: &str| panic!("{step:?}");
        let (e, _, closed) = other(delete_while(&hub, &shown, None, &moved));
        assert_eq!((e.status, e.code), (409, "not_a_worktree"));
        assert!(e.message.contains("notes-"), "{}", e.message);
        assert!(closed.is_empty() && odd.is_file());
        // It appears between the two checks.
        std::fs::remove_file(&odd).unwrap();
        let late = |step: Step, _: &str| {
            if step == Step::FirstCheck {
                std::fs::write(&odd, "mine").unwrap();
            }
        };
        let (e, _, _) = other(delete_while(&hub, &code(&hub), None, &late));
        assert_eq!(e.code, "not_a_worktree");
        assert!(odd.is_file() && !trash(&hub, "x").exists());
        std::fs::remove_file(&odd).unwrap();
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    /// AC16
    #[test]
    fn work_that_appears_after_the_confirmation_needs_a_new_one() {
        let hub = hub("late");
        let b = wt(&hub, "x", "b");
        write(b.join("notes.txt"), "mine");
        let acts: [(&str, &dyn Fn()); 3] = [
            ("another file", &|| write(b.join("more.txt"), "more")),
            ("new content", &|| write(b.join("notes.txt"), "MINE")),
            ("another worktree", &|| {
                write(wt(&hub, "y", "a").join("n"), "x")
            }),
        ];
        for (name, act) in acts {
            // Before the call.
            let (plan, losses, _, _) = unsaved(first(&hub));
            act();
            let r = delete_while(&hub, &plan, Some(&losses), &|_, _| {});
            assert!(unsaved(r).2, "{name}");
            // Between the two checks: undone, confirmed, and made again.
            for (path, was) in [("more.txt", None), ("notes.txt", Some("mine"))] {
                match was {
                    Some(was) => write(b.join(path), was),
                    None => drop(std::fs::remove_file(b.join(path))),
                }
            }
            let _ = std::fs::remove_file(wt(&hub, "y", "a").join("n"));
            let (plan, losses, _, _) = unsaved(first(&hub));
            let r = delete_while(&hub, &plan, Some(&losses), &|step, _| {
                if step == Step::FirstCheck {
                    act();
                }
            });
            let before = standing(&hub);
            let (_, code, changed, _) = unsaved(r);
            assert!(changed && code != losses, "{name}");
            assert!(before == standing(&hub));
            assert!(!trash(&hub, "x").exists() && !trash(&hub, "y").exists());
            assert!(!worktree_list(&hub, "a").contains("locked"));
        }
        assert!(log(&hub).is_empty());
        delete_confirmed(&hub);
    }

    /// AC40
    #[test]
    fn change_in_an_inner_repo_needs_a_new_confirmation() {
        for place in [
            "new/repo",
            "src",
            "scratch/repo",
            "scratch/bare",
            "scratch/mirror",
        ] {
            let hub = hub("inner");
            ignore(&hub, "scratch/\n");
            let a = wt(&hub, "x", "a");
            write(a.join("src/main.rs"), "fn main() {}\n");
            sh(&a, &["add", "."]);
            sh(&a, &["commit", "-q", "-m", "src"]);
            let inner = a.join(place);
            let kind = place.rsplit('/').next().unwrap();
            if matches!(kind, "bare" | "mirror") {
                let source = text(&base(&hub, "b"));
                let kind = format!("--{kind}");
                sh(&hub, &["clone", "-q", &kind, &source, &text(&inner)]);
            } else {
                init_repo(&inner);
            }
            let (mut plan, mut losses, _, shown) = unsaved(first(&hub));
            let reason = json!({"reason": "git_repository", "path": place});
            assert_eq!(losses_of_x(&shown)[0]["unlistable"], json!([reason]));
            let acts: [&dyn Fn(); 3] = [
                &|| {
                    let tree = sh(&inner, &["rev-parse", "HEAD^{tree}"]);
                    let commit = sh(&inner, &["commit-tree", &tree, "-m", "new"]);
                    sh(&inner, &["update-ref", "HEAD", &commit]);
                },
                &|| drop(sh(&inner, &["branch", "later"])),
                &|| write(inner.join("description"), "changed"),
            ];
            for act in acts {
                act();
                let r = delete_while(&hub, &plan, Some(&losses), &|_, _| {});
                let changed;
                (plan, losses, changed, _) = unsaved(r);
                assert!(changed && inner.is_dir(), "{place}");
            }
            let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
            assert_deleted(&hub, &done);
        }
    }

    /// AC41
    #[cfg(unix)]
    #[test]
    fn links_and_a_fifo_do_not_stop_the_deletion() {
        use std::os::unix::fs::symlink;
        let hub = hub("fifo");
        let a = wt(&hub, "x", "a");
        let outside = hub.parent().unwrap().join("outside.txt");
        write(outside.clone(), "secret");
        symlink(&outside, a.join("link")).unwrap();
        symlink("..", a.join("parent")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(a.join("pipe"))
            .status();
        assert!(made.unwrap().success());
        let (plan, losses, _, _) = unsaved(first(&hub));
        std::fs::remove_file(a.join("link")).unwrap();
        symlink("elsewhere", a.join("link")).unwrap();
        let r = delete_while(&hub, &plan, Some(&losses), &|_, _| {});
        let (plan, losses, changed, _) = unsaved(r);
        assert!(changed);
        let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
        assert_deleted(&hub, &done);
        assert_eq!(std::fs::read_to_string(outside).unwrap(), "secret");
    }

    /// A lock of a person on a worktree whose folder was deleted by hand is asked about. After a
    /// confirmed deletion was interrupted it is not.
    #[test]
    fn missing_worktree_with_a_lock_is_asked_about_unless_confirmed_before() {
        let hub = hub("missing-lock");
        lock_by_hand(&base(&hub, "a"), &wt(&hub, "x", "a"));
        let folder = wt(&hub, "x", "a");
        let aside = hub.parent().unwrap().join("aside");
        std::fs::rename(&folder, &aside).unwrap();
        let (_, _, _, shown) = unsaved(first(&hub));
        let losses = losses_of_x(&shown);
        assert_eq!(losses[0]["unlistable"][0]["reason"], "locked");
        // The same entry, now with its files in a `delete-<ms>` folder.
        let deleting = trash(&hub, "x").join("delete-1700000000000");
        std::fs::create_dir_all(&deleting).unwrap();
        std::fs::rename(&aside, deleting.join("a")).unwrap();
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    // ---- Partial, interrupted and repeated ----

    fn delete_folders(hub: &Path, id: &str) -> Vec<PathBuf> {
        removal::places(hub, id).unwrap().deleting()
    }

    /// AC18
    #[cfg(unix)]
    #[test]
    fn partial_failure_names_the_repo_and_a_retry_completes() {
        use crate::removal::tests::{permissions_work, writable};
        let hub = hub("partial");
        if !permissions_work(hub.parent().unwrap()) {
            return;
        }
        ignore(&hub, "target/\n");
        write(wt(&hub, "x", "b").join("notes.txt"), "mine");
        let sealed = wt(&hub, "x", "a").join("target/sealed");
        write(sealed.join("file"), "x");
        writable(&sealed, false);
        let (plan_code, losses, _, _) = unsaved(first(&hub));
        let r = delete_while(&hub, &plan_code, Some(&losses), &|_, _| {}).unwrap();
        assert_eq!(
            (&r["deleted"], &r["closed"]),
            (&json!(false), &json!(["x"]))
        );
        let left = delete_folders(&hub, "x")[0].join("a");
        let error = r["intents"][0]["repos"][0]["error"].as_str().unwrap();
        for part in [
            "`a`: could not delete",
            &left.display().to_string(),
            "The task stays.",
            "delete the task again",
        ] {
            assert!(error.contains(part), "{part}: {error}");
        }
        assert_eq!(
            r["intents"][0]["repos"][1],
            json!({"name": "b", "removed": true})
        );
        assert_eq!(r["intents"][1]["removed"], true);
        assert!(!wt(&hub, "x", "").exists() && !wt(&hub, "y", "").exists());
        assert!(task::load(&hub, TASK).is_ok());
        let p = plan(&hub, TASK).unwrap();
        let x = p["intents"].as_array().unwrap().iter();
        let x = x.clone().find(|i| i["id"] == "x").unwrap();
        assert_eq!((&x["unfinished"], &x["losses"]), (&json!(true), &json!([])));
        writable(&left.join("target/sealed"), true);
        let done = first(&hub).unwrap();
        assert_deleted(&hub, &done);
        // The retry deleted what was confirmed as lost before, and its record still says so.
        let last = log(&hub).pop().unwrap();
        assert_eq!(
            (&last["id"], &last["outcome"], &last["discarded_unsaved"]),
            (&json!("x"), &json!("removed"), &json!(true))
        );
    }

    /// R2: the first confirmation names what an earlier deletion left, also next to a new worktree.
    #[test]
    fn plan_names_a_left_over_next_to_a_live_folder() {
        let hub = hub("left-and-live");
        let left = trash(&hub, "x").join("delete-1700000000000/old");
        write(left.join("file"), "x");
        let p = plan(&hub, TASK).unwrap();
        let all = p["intents"].as_array().unwrap();
        let of = |id: &str| all.iter().find(|i| i["id"] == id).unwrap();
        assert_eq!(of("x")["unfinished"], true);
        assert_eq!(of("x")["worktrees"].as_array().unwrap().len(), 2);
        assert_eq!(of("y")["unfinished"], false);
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    /// What a process that is stopped at `at` leaves: nothing cleans up while a panic unwinds.
    fn stop_at(hub: &Path, losses: bool, at: (Step, &str)) {
        let (plan, code) = if losses {
            let (plan, code, _, _) = unsaved(first(hub));
            (plan, Some(code))
        } else {
            (code(hub), None)
        };
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            delete_while(hub, &plan, code.as_deref(), &|step, id| {
                if (step, id) == at {
                    std::panic::resume_unwind(Box::new("stopped"));
                }
            })
        }));
        assert!(stopped.is_err(), "{at:?} was never reached");
    }

    const STOPS: [(Step, &str); 13] = [
        (Step::FirstCheck, TASK),
        (Step::Moved, "x"),
        (Step::Moved, "y"),
        (Step::SecondCheck, TASK),
        (Step::Closed, "x"),
        (Step::Recorded, TASK),
        (Step::Approved, "x"),
        (Step::Approved, "y"),
        (Step::Deleted, "x"),
        (Step::Deleted, "y"),
        (Step::AllDeleted, TASK),
        (Step::SessionsStopped, TASK),
        // Without unsaved work the same steps run; one of them again.
        (Step::Approved, "x"),
    ];

    /// AC19
    #[test]
    fn stopped_deletion_is_finished_by_the_next_one() {
        for (i, at) in STOPS.into_iter().enumerate() {
            let has_losses = i + 1 < STOPS.len();
            let hub = hub("stopped");
            let notes = wt(&hub, "x", "b").join("notes.txt");
            if has_losses {
                write(notes.clone(), "mine");
            }
            stop_at(&hub, has_losses, at);
            // From this step on the work of `x` was approved for deletion.
            let approved = matches!(at, (Step::Approved | Step::Deleted | Step::AllDeleted, _));
            if has_losses && !approved {
                let (plan, losses, _, shown) = unsaved(first(&hub));
                assert!(shown.to_string().contains("notes.txt"), "{at:?}");
                assert_eq!(std::fs::read_to_string(&notes).unwrap(), "mine", "{at:?}");
                assert!(!worktree_list(&hub, "a").contains("locked"), "{at:?}");
                let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
                assert_deleted(&hub, &done);
            } else {
                let done = first(&hub).unwrap();
                assert_deleted(&hub, &done);
            }
            let last = |id: &str| {
                let all = outcomes(&hub);
                all.into_iter().rev().find(|(i, _)| i == id).unwrap().1
            };
            assert_eq!((last("x"), last("y")), ("removed".into(), "removed".into()));
        }
    }

    /// AC39
    #[test]
    fn stopped_deletion_keeps_a_lock_until_the_worktree_is_deleted() {
        for nested in [false, true] {
            for at in STOPS {
                let hub = hub("stopped-lock");
                let (clone, place) = match nested {
                    true => (base(&hub, "b"), nest(&hub)),
                    false => (base(&hub, "a"), wt(&hub, "x", "a")),
                };
                lock_by_hand(&clone, &place);
                stop_at(&hub, true, at);
                let is_locked = || {
                    let list = sh(&clone, &["worktree", "list", "--porcelain"]);
                    list.contains("locked on a usb disk")
                };
                let approved = matches!(at, (Step::Approved | Step::Deleted | Step::AllDeleted, _));
                if approved {
                    assert_deleted(&hub, &first(&hub).unwrap());
                } else {
                    let (plan, losses, _, _) = unsaved(first(&hub));
                    assert!(is_locked() && place.is_dir(), "{at:?}");
                    let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
                    assert_deleted(&hub, &done);
                }
            }
        }
    }

    /// AC39: a stop between unlock and removal of a person's lock.
    #[test]
    fn stop_between_unlock_and_removal_needs_no_new_confirmation() {
        let hub = hub("unlocked");
        let at = wt(&hub, "x", "a");
        lock_by_hand(&base(&hub, "a"), &at);
        stop_at(&hub, true, (Step::Approved, "y"));
        sh(&base(&hub, "a"), &["worktree", "unlock", &text(&at)]);
        assert_deleted(&hub, &first(&hub).unwrap());
    }

    /// AC39: the lock and its reason are the same after a second check that differs.
    #[test]
    fn second_check_that_differs_keeps_the_locks() {
        let hub = hub("differs-lock");
        let inner = nest(&hub);
        lock_by_hand(&base(&hub, "b"), &inner);
        lock_by_hand(&base(&hub, "a"), &wt(&hub, "x", "a"));
        let before = [worktree_list(&hub, "a"), worktree_list(&hub, "b")];
        let (plan, losses, _, _) = unsaved(first(&hub));
        let r = delete_while(&hub, &plan, Some(&losses), &|step, _| {
            if step == Step::FirstCheck {
                write(inner.join("late.txt"), "late");
            }
        });
        assert!(unsaved(r).2);
        assert_eq!(before, [worktree_list(&hub, "a"), worktree_list(&hub, "b")]);
        assert!(inner.join("late.txt").is_file());
    }

    /// AC38: a clone that breaks after the worktrees were approved for deletion.
    #[test]
    fn clone_that_breaks_later_is_only_a_warning() {
        for hub_is_a_repo in [false, true] {
            let hub = hub("breaks");
            if hub_is_a_repo {
                sh(&hub, &["init", "-q"]);
                sh(&hub, &["commit", "-q", "--allow-empty", "-m", "hub"]);
            }
            stop_at(&hub, false, (Step::Approved, "y"));
            break_clone(&base(&hub, "b"), "HEAD");
            let done = first(&hub).unwrap();
            assert_deleted(&hub, &done);
            let warnings = done["warnings"].as_array().unwrap();
            assert_eq!(warnings.len(), 1, "{done}");
            let clone = base(&hub, "b").display().to_string();
            assert!(warnings[0].as_str().unwrap().contains(&clone));
        }
    }

    /// AC38: broken from the start, also in a hub that is a git repo.
    #[test]
    fn broken_clone_does_not_stop_the_healthy_repo() {
        for what in crate::worktree::tests::BREAKS {
            let hub = hub("one-broken");
            sh(&hub, &["init", "-q"]);
            sh(&hub, &["commit", "-q", "--allow-empty", "-m", "hub"]);
            break_clone(&base(&hub, "b"), what);
            let done = delete_confirmed(&hub);
            assert_eq!(done["warnings"].as_array().unwrap().len(), 1, "{done}");
        }
    }

    /// The rename that approves the second of three intents fails: the first may only be deleted by
    /// then, and the others go back.
    #[test]
    fn failed_approval_names_the_approved_intent_and_a_retry_completes() {
        let hub = hub("approval");
        add(&hub, "z", TASK, true);
        write(wt(&hub, "x", "b").join("notes.txt"), "mine");
        let folders = || ["y", "z"].map(|id| snapshot(&wt(&hub, id, "")));
        let before = folders();
        let (plan, losses, _, _) = unsaved(first(&hub));
        let record = |lines: &[Value]| audit::append_all(Scope::Hub(&hub), removal::LOG, lines);
        let approve = |p: &Places| match p.trash.ends_with("y") {
            true => Err(refuse(409, "move_failed", "`y` could not be renamed.")),
            false => removal::approve_folder(p),
        };
        let failing = Probes {
            approve: &approve,
            ..probes(&|_, _| {}, &record)
        };
        let confirmed = Confirmed {
            plan: &plan,
            losses: Some(&losses),
        };
        let r = delete_with(&hub, TASK, Via::Cli, confirmed, &failing);
        let (e, _, closed) = other(r);
        assert_eq!((e.status, e.code), (409, "move_failed"));
        assert_eq!(closed, ["x"]);
        assert!(
            e.message.contains("The worktrees of `x` are") && e.message.contains("next try"),
            "{}",
            e.message
        );
        assert_eq!(delete_folders(&hub, "x").len(), 1);
        assert!(before == folders() && !trash(&hub, "y").exists() && !trash(&hub, "z").exists());
        assert!(!wt(&hub, "x", "").exists());
        for id in ["y", "z"] {
            let at = format!("worktrees/{id}/a");
            let list = worktree_list(&hub, "a");
            let entry = list.split("\n\n").find(|e| e.contains(&at)).unwrap();
            assert!(!entry.contains("locked"), "{entry}");
        }
        assert!(task::load(&hub, TASK).is_ok());
        // What was confirmed is not asked about again.
        let done = first(&hub).unwrap();
        assert_deleted(&hub, &done);
        assert!(!wt(&hub, "z", "").exists());
    }

    /// The worktrees are gone, but nobody can record it: the next try does.
    #[test]
    fn failed_end_record_keeps_the_task_and_a_retry_completes() {
        let hub = hub("noend");
        let shown = code(&hub);
        let record = |lines: &[Value]| match lines[0]["outcome"] == "started" {
            true => audit::append_all(Scope::Hub(&hub), removal::LOG, lines),
            false => Err("disk full".to_owned()),
        };
        let confirmed = Confirmed {
            plan: &shown,
            losses: None,
        };
        let r = delete_with(
            &hub,
            TASK,
            Via::Cli,
            confirmed,
            &probes(&|_, _| {}, &record),
        )
        .unwrap();
        assert_eq!(r["deleted"], false);
        let error = r["error"].as_str().unwrap();
        for part in [
            "could not be recorded: disk full",
            "The task stays. Delete it again.",
        ] {
            assert!(error.contains(part), "{error}");
        }
        assert!(!wt(&hub, "x", "").exists() && task::load(&hub, TASK).is_ok());
        assert_eq!(outcomes(&hub), pairs(&[("x", "started"), ("y", "started")]));
        assert_deleted(&hub, &first(&hub).unwrap());
        assert_eq!(
            outcomes(&hub)[2..],
            pairs(&[
                ("x", "started"),
                ("y", "started"),
                ("x", "removed"),
                ("y", "removed")
            ])
        );
    }

    /// AC21
    #[test]
    fn intent_added_during_the_deletion_keeps_the_task() {
        let hub = hub("added");
        let r = delete_while(&hub, &code(&hub), None, &|step, _| {
            if step == Step::AllDeleted {
                task::add_intent(&hub, "cli", TASK, "Late", None).unwrap();
            }
        });
        let r = r.unwrap();
        assert_eq!(r["deleted"], false);
        assert!(r["error"].as_str().unwrap().contains("`late`"), "{r}");
        assert!(task::load(&hub, TASK).is_ok());
        let done = first(&hub).unwrap();
        assert_eq!(done["closed"], json!(["late"]));
        assert_deleted(&hub, &done);
    }

    // ---- With sessions (Unix) ----

    #[cfg(unix)]
    mod with_sessions {
        use super::*;
        use crate::removal::tests::with_runner::{sessions, store_run, Ticking};
        use crate::removal::tests::{
            assert_way_out, group_leader, ident_before_a_clock_step, unsure_ident,
        };
        use std::os::unix::process::CommandExt;

        fn has_process(hub: &Path, id: &str) -> bool {
            runner::load(hub, id).unwrap().unwrap().has_process()
        }

        /// AC14
        #[test]
        fn no_worktree_is_moved_while_a_session_runs() {
            let hub = hub("session");
            let r = Ticking::start(sessions(&hub, &["x"], "sleep"));
            let shown = plan(&hub, TASK).unwrap();
            let all = shown["intents"].as_array().unwrap();
            let x = all.iter().find(|i| i["id"] == "x").unwrap();
            assert_eq!(x["session"], true);
            let done = delete_while(&hub, &code(&hub), None, &|step, _| {
                assert!(!has_process(&hub, "x"), "{step:?}");
            });
            assert_deleted(&hub, &done.unwrap());
            drop(r);
        }

        /// AC14: it does not stop in time.
        #[test]
        fn session_that_goes_on_refuses() {
            let hub = hub("stubborn");
            let r = Ticking::start(sessions(&hub, &["x"], "stubborn"));
            let before = standing(&hub);
            let shown = code(&hub);
            let confirmed = Confirmed {
                plan: &shown,
                losses: None,
            };
            let record = |_: &[Value]| panic!("nothing may be recorded");
            let short = Probes {
                stop_wait: Duration::from_millis(500),
                ..probes(&|step, _| panic!("{step:?}"), &record)
            };
            let answer = delete_with(&hub, TASK, Via::Cli, confirmed, &short);
            assert!(has_process(&hub, "x"));
            let refusal = answer.unwrap_err();
            assert_eq!((refusal.status(), refusal.code()), (409, "session_running"));
            let v = refusal.to_json();
            assert_eq!((&v["paused"], &v["closed"]), (&json!(["x"]), &json!([])));
            assert!(
                v["message"].as_str().unwrap().contains("stays paused"),
                "{v}"
            );
            assert!(before == standing(&hub));
            drop(r);
        }

        /// AC14: a run that cannot be read may still work.
        #[test]
        fn unreadable_run_refuses_while_its_session_lives() {
            let hub = hub("unknown-session");
            let mut r = sessions(&hub, &["x"], "sleep");
            let before = standing(&hub);
            let shown = code(&hub);
            let confirmed = Confirmed {
                plan: &shown,
                losses: None,
            };
            let good = std::sync::Mutex::new(None);
            // Without the runner's tick the process goes on.
            let on = |step: Step, _: &str| {
                if step == Step::SessionsStopped {
                    let text: String = good.lock().unwrap().take().unwrap();
                    store_run(&hub, "x", &text);
                }
                assert!(!has_process(&hub, "x"), "{step:?} with a live session");
            };
            let record = |_: &[Value]| panic!("nothing may be recorded");
            let short = Probes {
                stop_wait: Duration::from_secs(2),
                ..probes(&on, &record)
            };
            let refusal = std::thread::scope(|s| {
                s.spawn(|| {
                    while runner::load(&hub, "x").unwrap().unwrap().state != "paused" {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let mut good = good.lock().unwrap();
                    *good = Some(store_run(&hub, "x", "{"));
                });
                delete_with(&hub, TASK, Via::Cli, confirmed, &short).unwrap_err()
            });
            assert_eq!(
                (refusal.status(), refusal.code()),
                (500, "runner_unavailable")
            );
            let v = refusal.to_json();
            assert_eq!((&v["paused"], &v["closed"]), (&json!(["x"]), &json!([])));
            assert!(before == standing(&hub));
            store_run(&hub, "x", &good.lock().unwrap().take().unwrap());
            assert!(has_process(&hub, "x"));
            r.shutdown();
        }

        /// Records a run of `x` with this process.
        fn record_session(hub: &Path, pid: u32) {
            let _ = runner::enqueue(hub, "x", 1);
            let stored = runner::update(hub, "x", |r| -> Result<runner::Run, ()> {
                let mut r = r.unwrap();
                r.state = "running".into();
                r.pid = Some(pid);
                r.ident = crate::runner_loop::ident(pid);
                Ok(r)
            });
            stored.unwrap().unwrap();
        }

        fn set_ident(hub: &Path, ident: Option<runner::Ident>) {
            runner::update(hub, "x", |r| -> Result<runner::Run, ()> {
                Ok(runner::Run {
                    ident,
                    ..r.unwrap()
                })
            })
            .unwrap()
            .unwrap();
        }

        /// R6, AC14: the second check looks for sessions too, and for runs it cannot read.
        #[test]
        fn session_found_by_a_later_check_puts_everything_back() {
            for at in [Step::SessionsStopped, Step::FirstCheck, Step::Moved] {
                for readable in [true, false] {
                    let hub = hub("late-live");
                    let before = standing(&hub);
                    let mut session = std::process::Command::new("sleep")
                        .arg("60")
                        .process_group(0)
                        .spawn()
                        .unwrap();
                    let act = |step: Step, id: &str| {
                        if step == at && id != "y" {
                            record_session(&hub, session.id());
                            if !readable {
                                store_run(&hub, "x", "{");
                            }
                        }
                        assert!(
                            !matches!(step, Step::SecondCheck | Step::Closed),
                            "{at:?}: {step:?} with a live session"
                        );
                    };
                    let answer = delete_while(&hub, &code(&hub), None, &act);
                    session.kill().unwrap();
                    session.wait().unwrap();
                    let (e, paused, closed) = other(answer);
                    let expected = match readable {
                        true => (409, "session_running"),
                        false => (500, "runner_unavailable"),
                    };
                    assert_eq!((e.status, e.code), expected, "{at:?}");
                    assert!(paused.is_empty() && closed.is_empty());
                    assert!(before == standing(&hub), "{at:?}");
                    assert!(!trash(&hub, "x").exists() && !trash(&hub, "y").exists());
                }
            }
        }

        /// R6, AC14
        #[test]
        fn session_is_seen_after_a_clock_step() {
            let hub = hub("late-clock");
            let before = standing(&hub);
            let mut session = group_leader();
            let answer = delete_while(&hub, &code(&hub), None, &|step, _| {
                if step == Step::FirstCheck {
                    record_session(&hub, session.id());
                    set_ident(&hub, ident_before_a_clock_step(session.id()));
                }
            });
            session.kill().unwrap();
            session.wait().unwrap();
            let (e, paused, closed) = other(answer);
            assert_eq!((e.status, e.code), (409, "session_running"));
            assert!(paused.is_empty() && closed.is_empty());
            assert!(before == standing(&hub));
        }

        /// R6, AC42: nothing says whether the process is the session.
        #[test]
        fn unsure_session_refuses_with_a_way_out() {
            let hub = hub("late-unsure");
            let before = standing(&hub);
            let mut session = group_leader();
            let pid = session.id();
            let answer = delete_while(&hub, &code(&hub), None, &|step, _| {
                if step == Step::FirstCheck {
                    record_session(&hub, pid);
                    set_ident(&hub, unsure_ident(pid));
                }
            });
            session.kill().unwrap();
            session.wait().unwrap();
            let (e, _, closed) = other(answer);
            assert_eq!((e.status, e.code), (409, "session_running"));
            assert!(e.message.contains("Nothing was deleted"), "{}", e.message);
            assert_way_out(&e.message, pid);
            assert!(closed.is_empty() && before == standing(&hub));
            // The refusal lasts only as long as the process. Blocked, as the hub leaves such a run:
            // nobody ends a `running` one here, and the deletion would wait for that.
            runner::update(&hub, "x", |r| -> Result<runner::Run, ()> {
                let mut r = r.unwrap();
                r.state = "blocked".into();
                Ok(r)
            })
            .unwrap()
            .unwrap();
            assert_deleted(&hub, &first(&hub).unwrap());
        }

        /// R6: the answer of the second check names the session that this call stopped before.
        #[test]
        fn session_that_lives_again_is_named_with_the_paused_one() {
            let hub = hub("late-paused");
            let r = Ticking::start(sessions(&hub, &["x"], "sleep"));
            let ticking = std::cell::RefCell::new(Some(r));
            let session = std::cell::RefCell::new(None);
            let answer = delete_while(&hub, &code(&hub), None, &|step, id| {
                if (step, id) == (Step::Moved, "y") {
                    // Else the runner would end this run.
                    drop(ticking.borrow_mut().take());
                    let mut sleep = std::process::Command::new("sleep");
                    let child = sleep.arg("60").process_group(0).spawn().unwrap();
                    record_session(&hub, child.id());
                    *session.borrow_mut() = Some(child);
                }
            });
            let mut child = session.borrow_mut().take().unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            let v = answer.unwrap_err().to_json();
            assert_eq!(
                (&v["error"], &v["paused"], &v["closed"]),
                (&json!("session_running"), &json!(["x"]), &json!([]))
            );
            assert!(v["message"].as_str().unwrap().contains("stays paused"));
            assert!(wt(&hub, "x", "a").is_dir() && wt(&hub, "y", "a").is_dir());
        }

        /// A live run whose process is gone counts as stopped in the checks too.
        #[test]
        fn dead_process_of_a_live_run_does_not_refuse() {
            let hub = hub("late-dead");
            let done = delete_while(&hub, &code(&hub), None, &|step, id| {
                if (step, id) == (Step::Moved, "x") {
                    record_session(&hub, 1);
                    set_ident(&hub, None);
                }
            });
            assert_deleted(&hub, &done.unwrap());
        }

        /// AC15
        #[test]
        fn file_written_while_the_session_stops_is_not_deleted() {
            let hub = hub("late-session");
            let late = wt(&hub, "x", "b").join("late.txt");
            write(hub.parent().unwrap().join("late.path"), &text(&late));
            let r = Ticking::start(sessions(&hub, &["x"], "late"));
            let answer = first(&hub);
            let v = answer.as_ref().unwrap_err().to_json();
            assert_eq!(
                (&v["error"], &v["paused"]),
                (&json!("unsaved_work"), &json!(["x"]))
            );
            let (plan, losses, changed, shown) = unsaved(answer);
            assert!(!changed && losses_of_x(&shown).to_string().contains("late.txt"));
            assert!(late.is_file() && task::load(&hub, TASK).is_ok());
            assert_eq!(intent::current_of(&hub, "x"), Ok("build"));
            assert_eq!(runner::load(&hub, "x").unwrap().unwrap().state, "paused");
            // The plan in the answer was read after the stop, so both codes fit now.
            let done = delete_while(&hub, &plan, Some(&losses), &|_, _| {}).unwrap();
            assert_deleted(&hub, &done);
            drop(r);
        }

        /// AC15: other refusals after the stop say it too.
        #[test]
        fn later_refusals_name_the_stopped_session() {
            for code_of in ["move_failed", "record_failed"] {
                let hub = hub("stopped-refused");
                let r = Ticking::start(sessions(&hub, &["x"], "sleep"));
                let shown = code(&hub);
                let confirmed = Confirmed {
                    plan: &shown,
                    losses: None,
                };
                let record = |_: &[Value]| Err("disk full".to_owned());
                let block = |step: Step, _: &str| {
                    // Something stands where the worktrees have to go.
                    if step == Step::FirstCheck && code_of == "move_failed" {
                        std::fs::create_dir_all(trash(&hub, "y").join("checking")).unwrap();
                    }
                };
                let refusal =
                    delete_with(&hub, TASK, Via::Cli, confirmed, &probes(&block, &record))
                        .unwrap_err();
                let v = refusal.to_json();
                assert_eq!(
                    (&v["error"], &v["paused"]),
                    (&json!(code_of), &json!(["x"])),
                    "{v}"
                );
                assert!(
                    v["message"].as_str().unwrap().contains("stays paused"),
                    "{v}"
                );
                assert!(wt(&hub, "x", "a").is_dir() && wt(&hub, "y", "a").is_dir());
                drop(r);
            }
        }

        /// AC17
        #[test]
        fn session_that_started_after_the_plan_is_not_stopped() {
            let hub = hub("new-session");
            let shown = code(&hub);
            let r = Ticking::start(sessions(&hub, &["x"], "sleep"));
            match delete_while(&hub, &shown, None, &|_, _| {}) {
                Err(Refusal::PlanChanged { plan, paused }) => {
                    assert!(paused.is_empty());
                    let all = plan["intents"].as_array().unwrap();
                    let x = all.iter().find(|i| i["id"] == "x").unwrap();
                    assert_eq!(x["session"], true);
                }
                r => panic!("{r:?}"),
            }
            assert!(has_process(&hub, "x"));
            assert_eq!(runner::load(&hub, "x").unwrap().unwrap().state, "running");
            drop(r);
        }

        /// AC42: the run of a finished intent ends without a pause.
        #[test]
        fn finished_intent_with_a_running_session_is_waited_for() {
            for closed in [true, false] {
                let hub = hub("finished-session");
                let r = sessions(&hub, &["x"], "sleep");
                if closed {
                    intent::close(&hub, "x", "not needed").unwrap();
                } else {
                    change_state(&hub, "x", |st| {
                        for s in crate::stages::STAGES {
                            st["stages"][s.id] = json!({"status": "approved"});
                        }
                    });
                }
                let r = Ticking::start(r);
                let done = delete_while(&hub, &code(&hub), None, &|step, _| {
                    assert!(!has_process(&hub, "x"), "{step:?}");
                });
                // The runner may end it between the plan and the call.
                let done = match done {
                    Err(Refusal::PlanChanged { .. }) => first(&hub),
                    done => done,
                };
                let done = done.unwrap();
                assert_eq!(done["closed"], json!([]));
                assert_deleted(&hub, &done);
                drop(r);
            }
        }

        /// AC42
        #[test]
        fn unreadable_state_with_a_live_run_refuses() {
            let hub = hub("unreadable-session");
            let mut r = sessions(&hub, &["x"], "sleep");
            let good = std::fs::read_to_string(intent::intent_dir(&hub, "x").join("state.json"));
            // The task still names it.
            link(&hub);
            write_state(&hub, "x", "{");
            let (e, paused, closed) = other(first(&hub));
            assert_eq!((e.status, e.code), (500, "runner_write_failed"));
            assert!(e.message.contains("`x`"), "{}", e.message);
            assert!(paused.is_empty() && closed.is_empty());
            assert!(wt(&hub, "x", "a").is_dir() && has_process(&hub, "x"));
            write_state(&hub, "x", &good.unwrap());
            r.shutdown();
            write_state(&hub, "x", "{");
            assert_deleted(&hub, &first(&hub).unwrap());
        }
    }
}

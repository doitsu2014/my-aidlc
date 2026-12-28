//! A person edits a stage file in the app. A saved edit always goes back to the gate as it is
//! written: the stage is `ready` at its new version, and every later stage is reset.
//!
//! The save holds `worktree::lock`, which a session start needs too, so no session starts during
//! it. The state and the file change together in `state_file`.

use crate::intent::{self, traced, APPROVED, PENDING, READY, SKIPPED};
use crate::stages::{self, Stage};
use crate::state_file::{self, Change, StateError};
use crate::{ask, changes, runner, util, worktree};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The longest text the app edits.
pub const TEXT_MAX: usize = 256 * 1024;

const TRY_AGAIN: &str = "Nothing was saved. Try again in a few seconds.";

/// Why a save was refused. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// The text of the file as it is now, when it changed after it was opened.
    pub text: Option<String>,
    /// The stages the save would reset now, when that list changed after it was shown.
    pub resets: Option<Vec<String>>,
}

fn refuse(status: u16, code: &'static str, message: impl Into<String>) -> EditError {
    EditError {
        status,
        code,
        message: message.into(),
        text: None,
        resets: None,
    }
}

impl From<StateError> for EditError {
    fn from(e: StateError) -> EditError {
        let e = intent::GateError::from(e);
        let code = match e.code {
            "gate_failed" => "save_failed",
            code => code,
        };
        refuse(e.status, code, e.message)
    }
}

/// What a person sends to save.
pub struct Edit<'a> {
    pub text: &'a str,
    /// The version of the file the person opened (`opened` of [`status`]).
    pub opened: &'a str,
    /// The later stages the person was told will be reset.
    pub resets: &'a [String],
}

fn stage(id: &str) -> Result<&'static Stage, EditError> {
    stages::get(id).ok_or_else(|| refuse(404, "unknown_stage", format!("unknown stage {id}")))
}

/// Why the file of `s` cannot be edited now; `None` when it can.
fn blocked(hub: &Path, id: &str, st: &Value, s: &Stage) -> Result<Option<String>, EditError> {
    let cur = intent::current(st);
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Ok(Some("The intent is finished.".into()));
    }
    let row = &st["stages"][s.id];
    let status = row["status"].as_str().unwrap_or(PENDING);
    if status == SKIPPED {
        return Ok(Some("The stage was skipped.".into()));
    }
    let Ok(file) = std::fs::metadata(intent::intent_dir(hub, id).join(s.artifact)) else {
        return Ok(Some("The stage has no file yet.".into()));
    };
    let answered = row["note"].is_string() || row["stale"] != true;
    let open = status == READY || status == APPROVED || (cur == s.id && answered);
    if !open || stages::index(s.id) > stages::index(cur) {
        return Ok(Some(
            "This file is from before the last change. The stage writes it again.".into(),
        ));
    }
    if file.len() > TEXT_MAX as u64 {
        return Ok(Some(
            "The file is larger than 256 KiB, so it can only be read here.".into(),
        ));
    }
    let run = runner::load(hub, id).map_err(|m| refuse(500, "save_failed", m))?;
    if run.is_some_and(|r| r.may_work()) {
        return Ok(Some(
            "A session of this intent may be working. Pause the intent or wait.".into(),
        ));
    }
    Ok(None)
}

/// `{allowed, reason, becomes, resets, closes_questions, policy}` for the page. `becomes` is
/// `plan` when only a plan is ready after the save, and must be accepted before Build runs again;
/// else `ready`.
pub fn status(hub: &Path, id: &str, stage_id: &str) -> Result<Value, EditError> {
    let s = stage(stage_id)?;
    let st = state_file::read_state(hub, id)?;
    let reason = blocked(hub, id, &st, s)?;
    let dir = intent::intent_dir(hub, id);
    let policy =
        intent::effective_policy(hub, &st, s.id).map_err(|m| refuse(500, "save_failed", m))?;
    Ok(json!({
        "allowed": reason.is_none(),
        "reason": reason,
        "becomes": if s.id == "build" { "plan" } else { "ready" },
        "resets": intent::reset_later(&mut st.clone(), &dir, s),
        "closes_questions": ask::pending(hub, id).is_some(),
        "policy": policy,
    }))
}

/// The new text next to the file it replaces. It is deleted unless it was renamed.
struct Draft(PathBuf);

impl Draft {
    fn write(file: &Path, text: &str) -> Result<Draft, EditError> {
        let failed =
            |e: std::io::Error| refuse(500, "save_failed", format!("cannot write the file: {e}"));
        let mut random = [0u8; 8];
        util::os_random(&mut random).map_err(failed)?;
        let path = file.with_extension(format!("edit-{}.tmp", util::hex(&random)));
        // A new file: never one, or a link, that is already there.
        let mut new = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(failed)?;
        let draft = Draft(path);
        new.write_all(text.as_bytes()).map_err(failed)?;
        Ok(draft)
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Saves the text a person wrote as the file of a stage. `by` is that person.
pub fn save(
    hub: &Path,
    id: &str,
    stage_id: &str,
    edit: &Edit,
    by: &str,
    via: &str,
) -> Result<Value, EditError> {
    let mut refused = None;
    traced(hub, via, "stage.edited", Some(id), Some(stage_id), || {
        save_inner(hub, id, stage_id, edit, by, via).map_err(|e| {
            let m = e.message.clone();
            refused = Some(e);
            m
        })
    })
    .map_err(|m| refused.unwrap_or_else(|| refuse(500, "save_failed", m)))
}

fn save_inner(
    hub: &Path,
    id: &str,
    stage_id: &str,
    edit: &Edit,
    by: &str,
    via: &str,
) -> Result<Value, EditError> {
    let s = stage(stage_id)?;
    if edit.text.len() > TEXT_MAX {
        return Err(refuse(
            413,
            "text_too_large",
            "The text is larger than 256 KiB. Make it shorter.",
        ));
    }
    // An unknown intent leaves no lock file behind.
    state_file::read_state(hub, id)?;
    let _lock = worktree::lock(hub, id).map_err(|e| match e {
        worktree::LockError::Busy => refuse(
            409,
            "busy",
            format!("The files of `{id}` are in use by a removal, another save or a session start. {TRY_AGAIN}"),
        ),
        worktree::LockError::Io(m) => refuse(500, "lock_failed", m),
    })?;
    let dir = intent::intent_dir(hub, id);
    let file = dir.join(s.artifact);
    let draft = Draft::write(&file, edit.text)?;
    let revision = util::fingerprint(edit.text.as_bytes());

    let (reset, _) = state_file::change(hub, id, |st| {
        let extensions = check(hub, id, st, s, edit)?;
        let reset = intent::reset_later(st, &dir, s);
        if reset != edit.resets {
            let mut e = refuse(
                409,
                "resets_changed",
                "The stages that will be reset changed. Look at the list again.",
            );
            e.resets = Some(reset.iter().map(|r| (*r).to_owned()).collect());
            return Err(e);
        }
        intent::set_edited(st, s, &revision, extensions, by);
        intent::log(st, via, "edit", s.id, None);
        if let Some(h) = st["history"].as_array_mut().and_then(|h| h.last_mut()) {
            h["by"] = json!(by);
            h["from"] = json!(edit.opened);
            h["to"] = json!(revision);
            h["reset"] = json!(reset);
        }
        Ok(Change::save(reset)
            .while_same(file.clone(), Some(edit.opened.to_owned()))
            .then_rename(draft.0.clone(), file.clone()))
    })?;

    let mut out =
        json!({"id": id, "stage": s.id, "status": READY, "revision": revision, "reset": reset});
    // The edit is saved: what fails now is said, but it does not undo it.
    if let Err(m) = follow_up(hub, id, s, by, via) {
        out["warning"] = json!(m);
    }
    Ok(out)
}

/// The checks in their fixed order; the revisions of the stage's extensions.
fn check(
    hub: &Path,
    id: &str,
    st: &Value,
    s: &Stage,
    edit: &Edit,
) -> Result<Option<Value>, EditError> {
    if let Some(reason) = blocked(hub, id, st, s)? {
        return Err(refuse(409, "edit_not_allowed", reason));
    }
    let file = intent::intent_dir(hub, id).join(s.artifact);
    if state_file::file_hash(&file).as_deref() != Some(edit.opened) {
        let mut e = refuse(
            409,
            "file_changed",
            "The file changed after you opened it. Your text is not saved.",
        );
        e.text = std::fs::read_to_string(&file).ok();
        return Err(e);
    }
    let extensions =
        intent::check_text(hub, st, s, edit.text).map_err(|m| refuse(400, "incomplete", m))?;
    if matches!(s.id, "test" | "deploy") {
        let dirty = changes::dirty(hub, st).map_err(|m| refuse(500, "git_failed", m))?;
        if !dirty.is_empty() {
            return Err(refuse(
                409,
                "unsaved_changes",
                "This stage has unsaved code changes. Let it report first.",
            ));
        }
    }
    Ok(extensions)
}

fn follow_up(hub: &Path, id: &str, s: &Stage, by: &str, via: &str) -> Result<(), String> {
    let note = format!("**Not answered: {by} edited {}.**", s.artifact);
    ask::dismiss(hub, via, id, &note).map_err(|e| e.message)?;
    runner::requeue(hub, id, util::now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent::tests as fixture;
    use crate::state_file::{hook, put, read};

    fn revision(st: &Value, stage: &str) -> String {
        let row = &st["stages"][stage];
        let key = if stage == "build" && row["review_revision"].is_string() {
            "review_revision"
        } else {
            "revision"
        };
        row[key].as_str().unwrap_or_default().to_owned()
    }

    fn hash(hub: &Path, stage: &str) -> String {
        state_file::file_hash(&path(hub, stage)).unwrap_or_default()
    }

    fn path(hub: &Path, stage: &str) -> PathBuf {
        intent::intent_dir(hub, "x").join(stages::get(stage).unwrap().artifact)
    }

    /// Hub intent `x` with worktrees at `cur`, whose row is `row`. The stages before it are
    /// approved, and every stage has its file. `human` gates or delegated ones.
    fn at(name: &str, cur: &str, row: Value, human: bool) -> PathBuf {
        let hub = fixture::at_build(&format!("edit-{name}"));
        // The affected repos of the spec name this repo.
        std::fs::write(
            crate::repos::path(&hub),
            r#"{"repos":[{"name":"a","github":"acme/a"},{"name":"b","github":"acme/b"},{"name":"app","github":"acme/app"}]}"#,
        )
        .unwrap();
        for s in stages::STAGES.iter() {
            fixture::write_artifact(&hub, "x", s.id);
        }
        let mut st = read(&hub, "x").unwrap();
        let policy = if human { "human" } else { "delegated" };
        for s in stages::STAGES.iter() {
            let (at, now) = (stages::index(s.id), stages::index(cur));
            st["stages"][s.id] = if at < now {
                json!({"status": APPROVED, "revision": hash(&hub, s.id), "policy": policy})
            } else if at == now {
                row.clone()
            } else {
                json!({"status": PENDING})
            };
        }
        if now_open(cur) {
            st["stages"][cur]["policy"] = json!(policy);
        }
        put(&hub, &mut st).unwrap();
        hub
    }

    fn now_open(cur: &str) -> bool {
        stages::get(cur).is_some()
    }

    fn text(hub: &Path, stage: &str) -> String {
        std::fs::read_to_string(path(hub, stage)).unwrap() + "\nA person wrote this.\n"
    }

    fn resets(hub: &Path, stage: &str) -> Vec<String> {
        let v = status(hub, "x", stage).unwrap();
        serde_json::from_value(v["resets"].clone()).unwrap()
    }

    fn save_new(hub: &Path, stage: &str) -> Result<Value, EditError> {
        let (text, opened, resets) = (text(hub, stage), hash(hub, stage), resets(hub, stage));
        let edit = Edit {
            text: &text,
            opened: &opened,
            resets: &resets,
        };
        save(hub, "x", stage, &edit, "ann", "board")
    }

    /// The edited stage waits for its gate at the version of the file, without a rewrite order.
    fn assert_waits(hub: &Path, stage: &str) -> Value {
        let st = read(hub, "x").unwrap();
        let row = &st["stages"][stage];
        assert_eq!(st["stage"], stage, "{st}");
        assert_eq!(row["status"], READY, "{row}");
        assert_eq!(row["artifact_revision"], hash(hub, stage), "{row}");
        assert!(row.get("stale").is_none() && row.get("note").is_none());
        assert_eq!(row["edited"]["by"], "ann");
        let last = st["history"].as_array().unwrap().last().unwrap();
        assert_eq!(
            (&last["action"], &last["by"], &last["to"]),
            (&json!("edit"), &json!("ann"), &json!(hash(hub, stage)))
        );
        st
    }

    fn approve(
        hub: &Path,
        stage: &str,
        revision: Option<&str>,
    ) -> Result<Value, intent::GateError> {
        intent::gate(hub, "cli", "x", stage, "approve", revision, None)
    }

    #[test]
    fn edit_waiting_stage_makes_the_old_version_stale() {
        for human in [true, false] {
            let hub = at("ready", "plan", json!({"status": PENDING}), human);
            intent::report(&hub, "cli", Some("x"), "plan").unwrap();
            let old = hash(&hub, "plan");

            save_new(&hub, "plan").unwrap();

            let st = assert_waits(&hub, "plan");
            assert_eq!(
                st["stages"]["plan"]["policy"],
                if human { "human" } else { "delegated" }
            );
            let refused = approve(&hub, "plan", Some(&old)).unwrap_err();
            assert_eq!((refused.status, refused.code), (409, "stale_revision"));
            let new = hash(&hub, "plan");
            if human {
                approve(&hub, "plan", Some(&new)).unwrap();
            } else {
                intent::agent_review(&hub, "x", "plan", "approve", &new, None).unwrap();
            }
            let st = read(&hub, "x").unwrap();
            assert_eq!(st["stages"]["plan"]["status"], APPROVED);
            assert!(st["stages"]["plan"].get("edited").is_none(), "{st}");
        }
    }

    #[test]
    fn edit_approved_stage_resets_the_later_ones() {
        let ready = json!({"status": READY, "revision": "plan:1", "review_revision": "plan:1"});
        let hub = at("approved", "build", ready, true);

        let out = save_new(&hub, "plan").unwrap();

        let st = assert_waits(&hub, "plan");
        assert_eq!(out["reset"], json!(["design", "build"]));
        for later in ["design", "build"] {
            assert_eq!(
                st["stages"][later],
                json!({"status": PENDING, "stale": true})
            );
        }
        let last = st["history"].as_array().unwrap().last().unwrap();
        assert_eq!(last["reset"], json!(["design", "build"]));
    }

    #[test]
    fn edit_accepted_plan_must_be_accepted_again() {
        let row = json!({"status": READY, "revision": "plan:1", "review_revision": "plan:1",
                         "plan_accepted_revision": "plan:1"});
        let hub = at("accepted", "build", row, true);

        save_new(&hub, "build").unwrap();

        let st = assert_waits(&hub, "build");
        let build = &st["stages"]["build"];
        assert!(build["plan_accepted_revision"].is_null());
        let plan = format!("plan:{}", hash(&hub, "build"));
        assert_eq!(build["review_revision"], json!(plan));
        assert_eq!(build["revision"], json!(plan));
        assert!(!runner::build_pass2_due(&st, "build"));
    }

    #[test]
    fn edit_approved_build_runs_build_again() {
        let hub = at("build", "test", json!({"status": READY}), true);

        let out = save_new(&hub, "build").unwrap();

        assert_waits(&hub, "build");
        assert_eq!(out["reset"], json!(["test"]));
    }

    #[test]
    fn edit_sent_back_stage_answers_the_note() {
        let row = json!({"status": PENDING, "stale": true, "note": "rejected: say more"});
        let hub = at("sent-back", "design", row, true);

        save_new(&hub, "design").unwrap();

        assert_waits(&hub, "design");
    }

    #[test]
    fn edit_unreported_draft_becomes_ready() {
        let hub = at("draft", "design", json!({"status": PENDING}), false);

        save_new(&hub, "design").unwrap();

        assert_waits(&hub, "design");
    }

    fn assert_refused(hub: &Path, stage: &str, reason: &str) {
        let before = std::fs::read(intent::intent_dir(hub, "x").join("state.json")).unwrap();
        let shown = status(hub, "x", stage).unwrap();
        assert_eq!(shown["allowed"], false, "{shown}");
        assert!(
            shown["reason"].as_str().unwrap().contains(reason),
            "{shown}"
        );

        let e = save_new(hub, stage).unwrap_err();

        assert_eq!((e.status, e.code), (409, "edit_not_allowed"));
        assert!(e.message.contains(reason), "{e:?}");
        let after = std::fs::read(intent::intent_dir(hub, "x").join("state.json")).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn edit_old_file_is_refused() {
        let old = "from before the last change";
        let stale = json!({"status": PENDING, "stale": true});
        let hub = at("old", "design", stale, true);
        assert_refused(&hub, "design", old);
        assert_refused(&hub, "test", old);
    }

    #[test]
    fn edit_skipped_stage_is_refused() {
        let hub = at("skipped", "build", json!({"status": PENDING}), true);
        let mut st = read(&hub, "x").unwrap();
        st["stages"]["design"] = json!({"status": SKIPPED, "reason": "none"});
        put(&hub, &mut st).unwrap();
        assert_refused(&hub, "design", "skipped");
    }

    #[test]
    fn edit_finished_intent_is_refused() {
        let hub = at("closed", "design", json!({"status": READY}), true);
        intent::close(&hub, "x", "no need").unwrap();
        assert_refused(&hub, "design", "finished");
        let hub = at("done", "done", Value::Null, true);
        let mut st = read(&hub, "x").unwrap();
        for s in stages::STAGES.iter() {
            st["stages"][s.id] = json!({"status": APPROVED});
        }
        put(&hub, &mut st).unwrap();
        assert_refused(&hub, "plan", "finished");
    }

    #[test]
    fn edit_during_a_session_is_refused() {
        let hub = at("session", "design", json!({"status": READY}), true);
        runner::enqueue(&hub, "x", 1).unwrap();
        runner::update(&hub, "x", |r| -> Result<runner::Run, ()> {
            let mut r = r.unwrap();
            r.state = "running".into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        assert_refused(&hub, "design", "Pause the intent or wait");
    }

    #[test]
    fn refusals_change_nothing() {
        let hub = at("refusals", "test", json!({"status": READY}), true);
        let all = |hub: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(intent::intent_dir(hub, "x"))
                .unwrap()
                .flatten()
                .map(|e| (e.file_name(), std::fs::read(e.path()).unwrap_or_default()))
                .collect();
            names.sort();
            names
        };
        let good = text(&hub, "design");
        let opened = hash(&hub, "design");
        let reset = ["build".to_owned(), "test".to_owned()];
        let no_table = good.replace("## Affected repos", "## Other");
        let bad_table = good.replace("| app | test | 1 |", "| nope | test | 1 |");
        let no_heading = good.replace("## Requirements", "## Wishes");
        let long = "x".repeat(TEXT_MAX + 1);
        let before = all(&hub);
        type Case<'a> = (&'a str, &'a str, &'a [String], &'a str, &'a str);
        let cases: [Case; 6] = [
            (&good, "old", &reset, "file_changed", "changed after"),
            (&no_heading, &opened, &reset, "incomplete", "Requirements"),
            (&no_table, &opened, &reset, "incomplete", "Affected repos"),
            (&bad_table, &opened, &reset, "incomplete", "nope"),
            (&good, &opened, &reset[..1], "resets_changed", "reset"),
            (&long, &opened, &reset, "text_too_large", "256 KiB"),
        ];
        for (text, opened, resets, code, says) in cases {
            let edit = Edit {
                text,
                opened,
                resets,
            };
            let e = save(&hub, "x", "design", &edit, "ann", "board").unwrap_err();
            assert_eq!(e.code, code);
            assert!(e.message.contains(says), "{code}: {}", e.message);
            assert_eq!(e.text.is_some(), code == "file_changed");
            assert_eq!(e.resets.is_some(), code == "resets_changed");
            assert_eq!(all(&hub), before, "{code}");
        }
        // Test with code changes nobody committed.
        std::fs::write(hub.join(".dtech-aidlc/worktrees/x/a/new.txt"), "x").unwrap();
        assert_eq!(save_new(&hub, "test").unwrap_err().code, "unsaved_changes");
        assert_eq!(all(&hub), before);
        let held = worktree::lock(&hub, "x").ok().unwrap();
        assert_eq!(save_new(&hub, "design").unwrap_err().code, "busy");
        drop(held);
        assert_eq!(all(&hub), before);
    }

    #[cfg(unix)]
    #[test]
    fn save_writes_through_no_link_and_leaves_no_draft() {
        let hub = at("link", "design", json!({"status": PENDING}), true);
        let outside = hub.join("outside.md");
        std::fs::write(&outside, "mine").unwrap();
        let link = path(&hub, "design").with_extension("edit.tmp");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let names = || {
            let all = std::fs::read_dir(intent::intent_dir(&hub, "x")).unwrap();
            let mut names: Vec<_> = all.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let before = names();

        save_new(&hub, "design").unwrap();

        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine");
        assert!(path(&hub, "design").symlink_metadata().unwrap().is_file());
        assert_eq!(names(), before);
    }

    #[test]
    fn crash_before_rename_blocks_approval() {
        for stage in ["design", "build"] {
            let hub = at("crash", stage, json!({"status": PENDING}), true);
            intent::report(&hub, "cli", Some("x"), stage).unwrap();
            let old = revision(&read(&hub, "x").unwrap(), stage);
            hook::set(|at| at == hook::Point::BeforeRename);
            save_new(&hub, stage).unwrap_err();
            hook::clear();

            let new = revision(&read(&hub, "x").unwrap(), stage);
            assert_ne!(old, new);
            for named in [None, Some(old.as_str()), Some(new.as_str())] {
                let e = approve(&hub, stage, named).unwrap_err();
                assert_eq!(e.code, "stale_revision", "{stage} {named:?}");
            }
            // The person saves again.
            save_new(&hub, stage).unwrap();
            assert_waits(&hub, stage);
        }
    }

    #[test]
    fn accepting_an_edited_plan_starts_build() {
        for dirty in [false, true] {
            for named in [false, true] {
                let hub = at("accept", "build", json!({"status": PENDING}), true);
                save_new(&hub, "build").unwrap();
                if dirty {
                    std::fs::write(hub.join(".dtech-aidlc/worktrees/x/a/new.txt"), "x").unwrap();
                }
                let plan = format!("plan:{}", hash(&hub, "build"));

                let out = approve(&hub, "build", named.then_some(&plan)).unwrap();

                assert_eq!(out["status"], READY);
                let st = read(&hub, "x").unwrap();
                assert_eq!(st["stage"], "build");
                assert_eq!(st["stages"]["build"]["status"], READY);
                assert_eq!(st["stages"]["build"]["plan_accepted_revision"], json!(plan));
                assert_eq!(
                    st["history"].as_array().unwrap().last().unwrap()["action"],
                    "plan-accept"
                );
                runner::enqueue(&hub, "x", 1).unwrap();
                let run = runner::load(&hub, "x").unwrap().unwrap();
                assert_eq!(
                    runner::decide(&st, &run, Some("human"), None, 2, runner::Signal::None),
                    runner::Next::Spawn
                );
                let again = approve(&hub, "build", named.then_some(&plan)).unwrap_err();
                assert_eq!(again.code, "plan_accepted");
            }
        }
    }

    #[test]
    fn file_changed_after_approval_is_named() {
        let ready = json!({"status": READY});
        let hub = at("disk", "build", ready, true);
        let changed = |stage: &str| {
            let d = intent::detail(&hub, "x").unwrap();
            let rows = d["stages"].as_array().unwrap();
            rows.iter().find(|r| r["stage"] == stage).unwrap()["file_changed"].clone()
        };
        assert_eq!(changed("design"), false);

        std::fs::write(path(&hub, "design"), "other text").unwrap();

        assert_eq!(changed("design"), true);
        assert_eq!(changed("plan"), false);
        assert_eq!(changed("build"), false);
    }

    /// No approved stage may have other text than its approved version.
    fn assert_approved_text(hub: &Path) {
        let st = read(hub, "x").unwrap();
        for s in stages::STAGES.iter() {
            let row = &st["stages"][s.id];
            if row["status"] == APPROVED {
                let approved = row["revision"].as_str().unwrap();
                assert!(approved.ends_with(&hash(hub, s.id)), "{}: {st}", s.id);
            }
        }
    }

    #[test]
    fn edit_against_each_writer_100_rounds() {
        type Write = fn(&Path, &str) -> bool;
        let writers: [(&str, Write); 5] = [
            ("gate", |hub, rev| approve(hub, "design", Some(rev)).is_ok()),
            ("review", |hub, rev| {
                intent::agent_review(hub, "x", "design", "approve", rev, None).is_ok()
            }),
            ("model", |hub, _| {
                intent::set_model(hub, "cli", "x", "opus").is_ok()
            }),
            ("pushed", |hub, _| {
                intent::record_pushed(hub, "x", &[("a".into(), "f".repeat(40))]).is_ok()
            }),
            ("close", |hub, _| intent::close(hub, "x", "enough").is_ok()),
        ];
        for (name, write) in writers {
            let human = name != "review";
            let hub = at(name, "design", json!({"status": PENDING}), human);
            intent::report(&hub, "cli", Some("x"), "design").unwrap();
            let state = intent::intent_dir(&hub, "x").join("state.json");
            let start = std::fs::read(&state).unwrap();
            let original = std::fs::read(path(&hub, "design")).unwrap();
            let rev = hash(&hub, "design");
            for round in 0..100 {
                std::fs::write(&state, &start).unwrap();
                std::fs::write(path(&hub, "design"), &original).unwrap();
                let gate = std::sync::Barrier::new(2);
                let (edited, wrote) = std::thread::scope(|scope| {
                    let edit = scope.spawn(|| {
                        gate.wait();
                        save_new(&hub, "design").is_ok()
                    });
                    gate.wait();
                    std::thread::sleep(std::time::Duration::from_micros(round * 40));
                    let wrote = write(&hub, &rev);
                    (edit.join().unwrap(), wrote)
                });
                assert_approved_text(&hub);
                let st = read(&hub, "x").unwrap();
                let has = |action: &str| {
                    let h = st["history"].as_array().unwrap();
                    h.iter().any(|e| e["action"] == action)
                };
                assert_eq!(has("edit"), edited, "{name} {round}: {st}");
                let there = match name {
                    "gate" | "review" => has("approve"),
                    "model" => st["model"] == "opus",
                    "pushed" => st["repos"][0]["pushed"].is_string(),
                    _ => has("close"),
                };
                assert_eq!(there, wrote, "{name} {round}: {st}");
                let new_text = std::fs::read(path(&hub, "design")).unwrap() != original;
                assert_eq!(new_text, edited, "{name} {round}");
            }
        }
    }

    /// Each writer reads the state before an edit and saves after it.
    #[test]
    fn writer_that_read_before_an_edit_starts_again() {
        for name in ["model", "pushed", "close", "gate"] {
            let hub = at(name, "design", json!({"status": PENDING}), true);
            intent::report(&hub, "cli", Some("x"), "design").unwrap();
            let h = hub.clone();
            let mut done = false;
            hook::set(move |at| {
                if at == hook::Point::BeforeLock && !std::mem::replace(&mut done, true) {
                    save_new(&h, "design").unwrap();
                }
                false
            });
            let result = match name {
                "model" => intent::set_model(&hub, "cli", "x", "opus").map(drop),
                "pushed" => intent::record_pushed(&hub, "x", &[("a".into(), "f".repeat(40))]),
                "close" => intent::close(&hub, "x", "enough").map(drop),
                _ => approve(&hub, "design", None)
                    .map(drop)
                    .map_err(|e| e.code.into()),
            };
            hook::clear();

            let st = read(&hub, "x").unwrap();
            assert_eq!(st["stages"]["design"]["status"], READY, "{name}");
            assert!(st["stages"]["design"]["edited"].is_object(), "{name}");
            match name {
                "model" => assert_eq!(st["model"], "opus"),
                "pushed" => assert!(st["repos"][0]["pushed"].is_string()),
                "close" => assert!(st["closed"].is_object()),
                _ => assert_eq!(result, Err("stale_revision".to_owned())),
            }
        }
    }

    #[test]
    fn save_closes_questions_and_queues_but_keeps_a_pause() {
        for (state, after) in [("awaiting_approval", "queued"), ("paused", "paused")] {
            let hub = at("queue", "design", json!({"status": READY}), true);
            runner::enqueue(&hub, "x", 1).unwrap();
            runner::update(&hub, "x", |r| -> Result<runner::Run, ()> {
                let mut r = r.unwrap();
                r.state = state.into();
                Ok(r)
            })
            .unwrap()
            .unwrap();
            let questions = json!({"questions": [{"text": "Which one?", "options": ["A", "B"]}]});
            ask::ask(&hub, "cli", "x", &questions).unwrap();
            assert_eq!(
                status(&hub, "x", "design").unwrap()["closes_questions"],
                true
            );

            let out = save_new(&hub, "design").unwrap();

            assert!(out.get("warning").is_none(), "{out}");
            assert!(ask::pending(&hub, "x").is_none());
            assert_eq!(runner::load(&hub, "x").unwrap().unwrap().state, after);
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_session_starts_during_a_save() {
        use crate::removal::tests::with_runner;
        let hub = at("runner", "design", json!({"status": PENDING}), true);
        runner::enqueue(&hub, "x", 1).unwrap();
        let mut r = with_runner::runner(&hub);
        let state = |hub: &Path| runner::load(hub, "x").unwrap().unwrap();
        let h = hub.clone();
        hook::set(move |at| {
            if at == hook::Point::BeforeLock {
                r.tick(util::now_ms());
                let run = state(&h);
                assert_eq!((run.state.as_str(), run.pid), ("queued", None));
                assert_eq!(
                    run.reason.as_deref(),
                    Some("its files are in use by a removal or a save")
                );
            }
            false
        });

        save_new(&hub, "design").unwrap();
        hook::clear();

        assert_waits(&hub, "design");
        // The person sends it back, and now the session starts.
        intent::reject(&hub, "x", "design", "again").unwrap();
        let mut r = with_runner::runner(&hub);
        r.tick(util::now_ms());
        assert_eq!(state(&hub).state, "running", "{:?}", state(&hub).reason);
        r.shutdown();
    }
}

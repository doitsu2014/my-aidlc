//! Tasks in a hub: rows of the machine database (`db`), table `tasks(hub, id, n, json)`, where
//! `json` is `{id, title, description, type, status, repo_hints, intents}`. Ids are `t-NNNN`,
//! numbered highest + 1 per hub. Status is `New` on create, `Active` once the first intent starts,
//! and `Done` only on an explicit user action (final in P2a). `type` is a label only (no workflow
//! change); tasks created before it existed have no `type` key and stay untyped — the rows are
//! JSON documents, so there is no column to migrate and nothing is backfilled. A deleted task
//! keeps its row with `deleted` set, so its id is never given to a new task (its intents still
//! name it); every read treats it as missing. Errors are `(HTTP status, message)`.

use crate::{db, images, intent, repos, runner, situation, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

pub type Error = (u16, String);

/// The most bytes of UTF-8 a description may hold. Not the request body cap, which is larger.
pub const DESCRIPTION_MAX: usize = 65_536;

/// Refuses a new description over the limit; a longer one already stored stays readable.
fn check_description(text: &str) -> Result<(), Error> {
    if text.len() <= DESCRIPTION_MAX {
        return Ok(());
    }
    Err((
        400,
        format!(
            "the description is {} bytes; the limit is {} bytes (64 KiB)",
            thousands(text.len()),
            thousands(DESCRIPTION_MAX)
        ),
    ))
}

/// `70112` → `70,112`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a task is. A label for the board and its filter; it changes no workflow or template.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskType {
    #[default]
    Feature,
    Story,
    Bug,
}

impl TaskType {
    /// `feature`, `story` or `bug`; anything else is a 400 naming the accepted values.
    pub fn parse(s: &str) -> Result<TaskType, Error> {
        match s {
            "feature" => Ok(TaskType::Feature),
            "story" => Ok(TaskType::Story),
            "bug" => Ok(TaskType::Bug),
            _ => Err((
                400,
                format!("unknown task type {s}; use feature, story or bug"),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TaskType::Feature => "feature",
            TaskType::Story => "story",
            TaskType::Bug => "bug",
        }
    }
}

fn open() -> Result<Connection, Error> {
    db::open_default().map_err(|e| (500, e))
}

pub(crate) fn load(root: &Path, id: &str) -> Result<Value, Error> {
    load_in(&open()?, root, id)
}

pub(crate) fn load_in(c: &Connection, root: &Path, id: &str) -> Result<Value, Error> {
    let missing = || missing(id);
    if !util::valid_id(id) {
        return Err(missing());
    }
    let text: Option<String> = c
        .query_row(
            "SELECT json FROM tasks WHERE hub = ?1 AND id = ?2",
            params![db::key(root), id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| (500, format!("cannot read task {id}: {e}")))?;
    match serde_json::from_str::<Value>(&text.ok_or_else(missing)?) {
        Ok(v) if v["deleted"] == true => Err(missing()),
        Ok(v) if v.is_object() => Ok(v),
        _ => Err((500, format!("task {id} is not a valid task"))),
    }
}

fn missing(id: &str) -> Error {
    (404, format!("no task {id}; run dtech-aidlc task list"))
}

/// Loads the task, changes it with `edit` and writes it in one IMMEDIATE transaction, so no change
/// from any process is lost. `edit` returns the images it moved.
fn change(
    root: &Path,
    id: &str,
    edit: impl FnOnce(&Connection, &mut Value) -> Result<images::Moves, Error>,
) -> Result<Value, Error> {
    let fail = |e: rusqlite::Error| (500, format!("cannot write task {id}: {e}"));
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(fail)?;
    let mut t = load_in(&tx, root, id)?;
    let moves = edit(&tx, &mut t)?;
    write_in(&tx, root, &t)?;
    tx.commit().map_err(fail)?;
    moves.keep();
    Ok(t)
}

/// Inserts or updates the task's row. An update, not a replace: `UPDATE` triggers see it. A task
/// that was deleted since the caller read it stays deleted: that is a 404, as for every read.
fn write_in(c: &Connection, root: &Path, task: &Value) -> Result<(), Error> {
    let id = task["id"].as_str().unwrap_or_default();
    let written = c
        .execute(
            "INSERT INTO tasks(hub, id, n, json) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(hub, id) DO UPDATE SET n = excluded.n, json = excluded.json
             WHERE NOT json_valid(tasks.json) OR json_extract(tasks.json, '$.deleted') IS NOT 1",
            params![db::key(root), id, number(id), task.to_string()],
        )
        .map_err(|e| (500, format!("cannot write task {id}: {e}")))?;
    if written == 0 {
        return Err(missing(id));
    }
    Ok(())
}

/// Every hint must name a repo in the hub's `repos.json`.
fn check_hints(root: &Path, hints: &[String]) -> Result<(), Error> {
    let known = repos::load_hub(root).map_err(|e| (500, e))?;
    match hints.iter().find(|h| !known.iter().any(|r| &r.name == *h)) {
        Some(h) => Err((400, format!("unknown repo hint {h}; add it to repos.json"))),
        None => Ok(()),
    }
}

/// The number of a `t-NNNN` id; `None` for any other id.
pub(crate) fn number(id: &str) -> Option<i64> {
    id.strip_prefix("t-")
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
}

pub fn new(
    root: &Path,
    title: &str,
    description: &str,
    kind: TaskType,
    hints: Vec<String>,
) -> Result<Value, Error> {
    let title = title.trim();
    if title.is_empty() {
        return Err((400, "a title is required".into()));
    }
    check_description(description)?;
    check_hints(root, &hints)?;
    let fail = |e: rusqlite::Error| (500, format!("cannot create the task: {e}"));
    let key = db::key(root);
    let mut c = open()?;
    // Highest + 1 and the insert in one IMMEDIATE transaction: no two processes get one id.
    let tx = db::immediate(&mut c).map_err(fail)?;
    let n: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(n), 0) + 1 FROM tasks WHERE hub = ?1",
            [&key],
            |r| r.get(0),
        )
        .map_err(fail)?;
    let id = format!("t-{n:04}");
    let task = json!({"id": id, "title": title, "description": description,
                      "type": kind.as_str(), "status": "New", "repo_hints": hints, "intents": []});
    tx.execute(
        "INSERT INTO tasks(hub, id, n, json) VALUES(?1, ?2, ?3, ?4)",
        params![key, id, n, task.to_string()],
    )
    .map_err(fail)?;
    let moves = images::bind_task(&tx, root, &id, description).map_err(of_images)?;
    tx.commit().map_err(fail)?;
    moves.keep();
    Ok(task)
}

fn of_images(e: crate::ask::Refused) -> Error {
    (e.status, e.message)
}

/// All tasks by number (other ids last, by id), each with `suggest_done` and `intents_detail`
/// (the rows of `detail`). An unreadable row is left out.
pub fn list(root: &Path) -> Result<Value, Error> {
    let fail = |e: rusqlite::Error| (500, format!("cannot read the tasks: {e}"));
    let c = open()?;
    let mut st = c
        .prepare("SELECT json FROM tasks WHERE hub = ?1 ORDER BY n IS NULL, n, id")
        .map_err(fail)?;
    let rows = st
        .query_map([db::key(root)], |r| r.get::<_, String>(0))
        .map_err(fail)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    let mut tasks: Vec<Value> = rows
        .iter()
        .filter_map(|t| {
            serde_json::from_str::<Value>(t)
                .ok()
                .filter(|v| v.is_object() && v["deleted"] != true)
        })
        .collect();
    for t in &mut tasks {
        t["suggest_done"] = json!(suggest_done(root, t));
        // ponytail: rows follow stored intents; a lost link shows only on the task page — merge via one intent scan if it matters
        t["intents_detail"] = intent_rows(root, &t["intents"]);
    }
    Ok(Value::Array(tasks))
}

/// The task, with `intents` merged with the intents whose state names it (a lost link is
/// repaired in the view, spec D5), plus `suggest_done`.
pub fn show(root: &Path, id: &str) -> Result<Value, Error> {
    let mut t = load(root, id)?;
    let mut ids: Vec<Value> = t["intents"].as_array().cloned().unwrap_or_default();
    for i in intent::in_task(root, id) {
        if !ids.contains(&json!(i)) {
            ids.push(json!(i));
        }
    }
    t["intents"] = Value::Array(ids);
    t["suggest_done"] = json!(suggest_done(root, &t));
    Ok(t)
}

/// `New`/`Active` → `Done`; a Done task is returned unchanged.
pub fn done(root: &Path, id: &str) -> Result<Value, Error> {
    change(root, id, |_, t| {
        t["status"] = json!("Done");
        Ok(images::Moves::default())
    })
}

/// The fields of a task a person can change; `None` keeps the stored value.
#[derive(Debug, Default)]
pub struct Edit {
    pub title: Option<String>,
    pub description: Option<String>,
    pub kind: Option<TaskType>,
    pub hints: Option<Vec<String>>,
}

/// Changes the task's title, description, type or repo hints (any status). Hints apply to the
/// intents added after the change; started intents keep their repos.
pub fn update(root: &Path, id: &str, edit: Edit) -> Result<Value, Error> {
    change(root, id, |tx, t| {
        if let Some(title) = &edit.title {
            let title = title.trim();
            if title.is_empty() {
                return Err((400, "a title is required".into()));
            }
            t["title"] = json!(title);
        }
        if let Some(d) = &edit.description {
            check_description(d)?;
            t["description"] = json!(d);
        }
        if let Some(k) = edit.kind {
            t["type"] = json!(k.as_str());
        }
        if let Some(h) = &edit.hints {
            check_hints(root, h)?;
            t["repo_hints"] = json!(h);
        }
        match &edit.description {
            Some(d) => images::bind_task(tx, root, id, d).map_err(of_images),
            None => Ok(images::Moves::default()),
        }
    })
}

/// Marks the task deleted, unless it has an intent that is not in `seen`: those are returned, and
/// nothing is written. The row is read again in the same transaction, so an intent that is added
/// at this moment is either seen here or its own write fails.
pub(crate) fn mark_deleted(root: &Path, id: &str, seen: &[String]) -> Result<Vec<String>, Error> {
    let fail = |e: rusqlite::Error| (500, format!("cannot delete task {id}: {e}"));
    let key = db::key(root);
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(fail)?;
    let text: Option<String> = tx
        .query_row(
            "SELECT json FROM tasks WHERE hub = ?1 AND id = ?2",
            params![key, id],
            |r| r.get(0),
        )
        .optional()
        .map_err(fail)?;
    let mut t: Value = text
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|t: &Value| t.is_object() && t["deleted"] != true)
        .ok_or_else(|| missing(id))?;
    let linked = t["intents"].as_array().into_iter().flatten();
    let mut added: Vec<String> = linked
        .filter_map(|i| i.as_str().map(str::to_owned))
        .chain(intent::in_task(root, id))
        .filter(|i| !seen.contains(i))
        .collect();
    added.sort();
    added.dedup();
    if !added.is_empty() {
        return Ok(added);
    }
    t["intents"] = json!(seen);
    t["deleted"] = json!(true);
    t["deleted_at"] = json!(util::now_iso());
    tx.execute(
        "UPDATE tasks SET json = ?3 WHERE hub = ?1 AND id = ?2",
        params![key, id, t.to_string()],
    )
    .map_err(fail)?;
    tx.commit().map_err(fail)?;
    Ok(Vec::new())
}

/// Starts an intent under the task (hints default to the task's) and links it.
pub fn add_intent(
    root: &Path,
    via: &str,
    task_id: &str,
    title: &str,
    hints: Option<Vec<String>>,
) -> Result<Value, Error> {
    add_intent_with(root, via, task_id, title, hints, None, runner::enqueue)
}

/// A follow-up intent in the task of `parent` (its child), queued like [`add_intent`]. `seed`,
/// when given, is written to the new intent's `ci-failure.md` before it is queued, so Plan reads
/// it.
pub fn add_followup(
    root: &Path,
    via: &str,
    parent: &str,
    title: &str,
    seed: Option<&str>,
) -> Result<Value, Error> {
    let st = intent::state(root, parent).map_err(|e| (404, e))?;
    let Some(task_id) = st["task"].as_str() else {
        return Err((409, format!("{parent} is not in a task")));
    };
    let hints: Vec<String> = st["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["name"].as_str().map(str::to_owned))
        .collect();
    let hints = if hints.is_empty() { None } else { Some(hints) };
    add_intent_with(
        root,
        via,
        task_id,
        title,
        hints,
        Some((parent, seed)),
        runner::enqueue,
    )
}

/// `add_intent` with the enqueue step injected. All or nothing (P2c fix 5): when the enqueue or
/// the task write fails, the new intent folder and its runner state are removed.
// ponytail: the rolled-back intent's `intent.started` telemetry event stays; telemetry is append-only.
fn add_intent_with(
    root: &Path,
    via: &str,
    task_id: &str,
    title: &str,
    hints: Option<Vec<String>>,
    child: Option<(&str, Option<&str>)>,
    enqueue: fn(&Path, &str, i64) -> Result<runner::Run, String>,
) -> Result<Value, Error> {
    let t = load(root, task_id)?;
    if t["status"] == "Done" {
        return Err((409, format!("task {task_id} is Done")));
    }
    let hints = match hints {
        Some(h) => h,
        None => serde_json::from_value(t["repo_hints"].clone()).unwrap_or_default(),
    };
    check_hints(root, &hints)?;
    if title.trim().is_empty() {
        return Err((400, "a title is required".into()));
    }
    let parent = child.map(|(p, _)| p);
    let out = intent::start_in_task(root, via, title, parent, Some((task_id, hints)))
        .map_err(|e| (500, e))?;
    let id = out["id"].as_str().unwrap_or_default().to_owned();
    let seeded = match child.and_then(|(_, s)| s) {
        Some(text) => std::fs::write(intent::intent_dir(root, &id).join("ci-failure.md"), text)
            .map_err(|e| (500, format!("cannot write ci-failure.md: {e}"))),
        None => Ok(()),
    };
    let linked = seeded
        .and_then(|_| enqueue(root, &id, util::now_ms()).map_err(|e| (500, e)))
        .and_then(|_| {
            // The task as it is now: a person may have changed it since the checks above.
            change(root, task_id, |_, t| {
                if !t["intents"].is_array() {
                    t["intents"] = json!([]);
                }
                t["intents"].as_array_mut().expect("array").push(json!(id));
                if t["status"] == "New" {
                    t["status"] = json!("Active");
                }
                Ok(images::Moves::default())
            })
        });
    if let Err(e) = linked {
        let _ = std::fs::remove_dir_all(intent::intent_dir(root, &id));
        let _ = runner::forget(root, &id);
        return Err(e);
    }
    Ok(out)
}

/// Spec D6: not Done, at least one intent, every intent `done` or `closed`, at least one `done`.
pub fn suggest_done(root: &Path, task: &Value) -> bool {
    let Some(ids) = task["intents"].as_array().filter(|a| !a.is_empty()) else {
        return false;
    };
    if task["status"] == "Done" {
        return false;
    }
    let states: Option<Vec<&str>> = ids
        .iter()
        .map(|i| intent::current_of(root, i.as_str()?).ok())
        .collect();
    states.is_some_and(|s| {
        s.iter()
            .all(|c| matches!(*c, intent::DONE | intent::CLOSED))
            && s.contains(&intent::DONE)
    })
}

/// `show` plus `intents_detail`: per intent its title, current stage and status, repos and
/// runner state; an intent whose state cannot be read is `"status": "unreadable"`.
pub fn detail(root: &Path, id: &str) -> Result<Value, Error> {
    let mut t = show(root, id)?;
    t["intents_detail"] = intent_rows(root, &t["intents"]);
    Ok(t)
}

/// One `{id, title, stage, status, repos, runner, runner_reason, runner_block}` row per intent
/// id in `ids` (`runner_block`: [`runner::block_info`]).
fn intent_rows(root: &Path, ids: &Value) -> Value {
    let rows: Vec<Value> = ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i.as_str())
        .map(|i| match intent::status(root, Some(i)) {
            Ok(s) => {
                let cur = s["stage"].clone();
                let row = s["stages"].as_array().and_then(|rows| rows.iter().find(|r| r["stage"] == cur));
                let status = row.map_or(cur.clone(), |r| r["status"].clone());
                let repos = s.get("repos").cloned().unwrap_or_else(|| json!([]));
                let run = runner::load(root, i).ok().flatten();
                let runner = run.as_ref().map_or(Value::Null, |r| json!(r.state));
                let block = run.as_ref().map_or(Value::Null, |r| runner::block_info(&s, r));
                let reason = run.and_then(|r| r.reason).map_or(Value::Null, Value::from);
                let mut facts = s.clone();
                facts["runner"] = json!({"state": runner, "reason": reason, "block": block});
                let situation = situation::of(&facts, situation::Prs::NotRead);
                json!({"id": i, "title": s["title"], "stage": cur, "status": status, "repos": repos, "runner": runner, "runner_reason": reason, "runner_block": block, "situation": situation})
            }
            Err(_) => json!({"id": i, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null}),
        })
        .collect();
    rows.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn write(root: &Path, task: &Value) -> Result<(), Error> {
        write_in(&open()?, root, task)
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-task-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d
    }

    /// AC7: also the eleventh image is refused, and a refusal changes nothing.
    #[test]
    fn images_are_bound_dropped_and_refused_by_name() {
        let root = tmp("images");
        let draft = |name: &str| {
            let png = images::tests::png(2, 2, 3);
            images::store_draft(&root, name, &png, 1).unwrap().id
        };
        let link = |name: &str, id: &str| format!("![{name}](hub-image:{id})");
        let (a, b) = (draft("a.png"), draft("b.png"));
        let text = format!("See {} and {}", link("a.png", &a), link("b.png", &b));
        let t = new(&root, "T", &text, TaskType::Bug, vec![]).unwrap();
        let id = t["id"].as_str().unwrap();
        let bound = |task: &str| -> Vec<String> {
            let all = images::of_task(&root, task).unwrap();
            all.into_iter().map(|i| i.id).collect()
        };
        assert_eq!(bound(id), [a.clone(), b.clone()]);
        let edit = |id: &str, text: &str| {
            let description = Some(text.to_owned());
            update(
                &root,
                id,
                Edit {
                    description,
                    ..Edit::default()
                },
            )
        };

        let other = new(&root, "O", "", TaskType::Bug, vec![]).unwrap();
        let other = other["id"].as_str().unwrap();
        for text in [link("shot", &a), link("shot", "0123")] {
            let (status, message) = edit(other, &text).unwrap_err();
            assert_eq!(status, 400);
            assert!(message.contains("The image shot is not there"), "{message}");
        }
        let many: String = (0..11)
            .map(|n| link(&format!("n{n}"), &draft("n.png")))
            .collect();
        let (_, message) = edit(other, &many).unwrap_err();
        assert!(
            message.contains("n10") && message.contains("at most 10"),
            "{message}"
        );
        assert_eq!(bound(other), Vec::<String>::new());
        assert_eq!(load(&root, other).unwrap()["description"], "");

        edit(id, &link("b.png", &b)).unwrap();
        assert_eq!(bound(id), std::slice::from_ref(&b));
        assert_eq!(images::read(&root, &a).unwrap_err().status, 404);
        // Another change of the task keeps its images.
        let title = Some("New".to_owned());
        update(
            &root,
            id,
            Edit {
                title,
                ..Edit::default()
            },
        )
        .unwrap();
        assert_eq!(bound(id), [b]);
    }

    #[test]
    fn next_id_skips_existing() {
        let root = tmp("ids");
        assert_eq!(
            new(&root, "a", "", TaskType::Feature, vec![]).unwrap()["id"],
            "t-0001"
        );
        write(&root, &json!({"id": "t-0007", "title": "x"})).unwrap();
        write(&root, &json!({"id": "notes", "title": "y"})).unwrap();
        assert_eq!(
            new(&root, "b", "", TaskType::Feature, vec![]).unwrap()["id"],
            "t-0008"
        );
        assert_eq!(
            new(&root, "  ", "", TaskType::Feature, vec![]),
            Err((400, "a title is required".into()))
        );
        let e = new(&root, "c", "", TaskType::Feature, vec!["nope".into()]).unwrap_err();
        assert_eq!(e.0, 400);
        assert!(
            e.1.contains("nope") && e.1.contains("repos.json"),
            "{}",
            e.1
        );
        let ids: Vec<Value> = list(&root)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].clone())
            .collect();
        assert_eq!(
            ids,
            [
                json!("t-0001"),
                json!("t-0007"),
                json!("t-0008"),
                json!("notes")
            ]
        );
    }

    #[test]
    fn update_edits_and_a_deleted_id_is_not_given_again() {
        let root = tmp("edit");
        new(&root, "a", "old", TaskType::Feature, vec![]).unwrap();
        let t = update(
            &root,
            "t-0001",
            Edit {
                title: Some("  b ".into()),
                kind: Some(TaskType::Bug),
                ..Edit::default()
            },
        )
        .unwrap();
        assert_eq!(
            (&t["title"], &t["description"], &t["type"]),
            (&json!("b"), &json!("old"), &json!("bug"))
        );
        let e = |edit| update(&root, "t-0001", edit).unwrap_err().0;
        assert_eq!(
            e(Edit {
                title: Some(" ".into()),
                ..Edit::default()
            }),
            400
        );
        assert_eq!(
            e(Edit {
                hints: Some(vec!["nope".into()]),
                ..Edit::default()
            }),
            400
        );
        assert_eq!(update(&root, "t-0009", Edit::default()).unwrap_err().0, 404);
        let one = add_intent(&root, "cli", "t-0001", "one", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(mark_deleted(&root, "t-0001", &[one]), Ok(vec![]));
        assert_eq!(load(&root, "t-0001").unwrap_err().0, 404);
        assert!(list(&root).unwrap().as_array().unwrap().is_empty());
        // The deleted id is never given again.
        assert_eq!(
            new(&root, "c", "", TaskType::Feature, vec![]).unwrap()["id"],
            "t-0002"
        );
    }

    /// Another process changes the description while the title is saved.
    #[test]
    fn update_keeps_a_change_that_was_not_committed_yet() {
        let root = tmp("lost");
        new(&root, "a", "old", TaskType::Feature, vec![]).unwrap();
        let mut c = open().unwrap();
        let tx = db::immediate(&mut c).unwrap();
        let mut t = load_in(&tx, &root, "t-0001").unwrap();
        t["description"] = json!("new");
        write_in(&tx, &root, &t).unwrap();
        let title = std::thread::spawn({
            let root = root.clone();
            move || {
                let title = Some("b".to_owned());
                let edit = Edit {
                    title,
                    ..Edit::default()
                };
                update(&root, "t-0001", edit)
            }
        });
        // Time for the other thread to read the task too early, which must not happen.
        std::thread::sleep(std::time::Duration::from_millis(200));
        tx.commit().unwrap();

        title.join().unwrap().unwrap();

        let t = load(&root, "t-0001").unwrap();
        assert_eq!(
            (&t["title"], &t["description"]),
            (&json!("b"), &json!("new"))
        );
    }

    /// AC21: a write by someone who read the task before it was deleted.
    #[test]
    fn write_after_the_deletion_does_not_bring_the_task_back() {
        let root = tmp("late");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let stale = load(&root, "t-0001").unwrap();
        assert_eq!(mark_deleted(&root, "t-0001", &[]), Ok(vec![]));
        assert_eq!(write(&root, &stale).unwrap_err().0, 404);
        assert_eq!(load(&root, "t-0001").unwrap_err().0, 404);
        assert_eq!(mark_deleted(&root, "t-0001", &[]).unwrap_err().0, 404);

        // `add_intent` read the task, then it is deleted, then the new intent is linked.
        new(&root, "b", "", TaskType::Feature, vec![]).unwrap();
        let e = add_intent_with(
            &root,
            "cli",
            "t-0002",
            "late",
            None,
            None,
            |root, id, now| {
                let run = runner::enqueue(root, id, now);
                assert_eq!(mark_deleted(root, "t-0002", &[id.to_owned()]), Ok(vec![]));
                run
            },
        )
        .unwrap_err();
        assert_eq!(e.0, 404);
        assert!(!intent::intent_dir(&root, "late").exists());
        assert_eq!(runner::load(&root, "late"), Ok(None));
        assert_eq!(load(&root, "t-0002").unwrap_err().0, 404);
    }

    /// AC21
    #[test]
    fn mark_deleted_with_a_new_intent_keeps_the_task() {
        let root = tmp("late-intent");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let id = add_intent(&root, "cli", "t-0001", "one", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(mark_deleted(&root, "t-0001", &[]), Ok(vec![id.clone()]));
        // Also when only its own state names the task yet.
        let mut t = load(&root, "t-0001").unwrap();
        t["intents"] = json!([]);
        write(&root, &t).unwrap();
        assert_eq!(mark_deleted(&root, "t-0001", &[]), Ok(vec![id.clone()]));
        assert!(load(&root, "t-0001").is_ok());
        assert_eq!(mark_deleted(&root, "t-0001", &[id]), Ok(vec![]));
        assert_eq!(load(&root, "t-0001").unwrap_err().0, 404);
    }

    #[test]
    fn show_repairs_missing_intent_link() {
        let root = tmp("repair");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let id = add_intent(&root, "cli", "t-0001", "one", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut t = load(&root, "t-0001").unwrap();
        assert_eq!(
            (t["status"].clone(), t["intents"].clone()),
            (json!("Active"), json!([id]))
        );
        t["intents"] = json!([]);
        write(&root, &t).unwrap();
        assert_eq!(show(&root, "t-0001").unwrap()["intents"], json!([id]));
        assert_eq!(show(&root, "t-0002").unwrap_err().0, 404);
    }

    #[test]
    fn add_intent_rolls_back() {
        let root = tmp("rollback");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let count = || {
            std::fs::read_dir(intent::intents_dir(&root))
                .map(|d| d.count())
                .unwrap_or(0)
        };
        let before = count();
        let e = add_intent_with(&root, "cli", "t-0001", "one", None, None, |_, _, _| {
            Err("boom".into())
        })
        .unwrap_err();
        assert_eq!(e, (500, "boom".into()));
        assert_eq!(count(), before, "the intent folder was left behind");
        assert_eq!(load(&root, "t-0001").unwrap()["intents"], json!([]));
        let id = add_intent(&root, "cli", "t-0001", "two", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(load(&root, "t-0001").unwrap()["intents"], json!([id]));
        assert_eq!(runner::load(&root, &id).unwrap().unwrap().state, "queued");
    }

    /// AC19 (BR-HUB-09): when the task write fails after a successful enqueue, the rollback
    /// removes the intent folder and its runner state.
    #[test]
    fn add_intent_rollback_forgets_runner_state() {
        let root = tmp("rollback-runner");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let count = || {
            std::fs::read_dir(intent::intents_dir(&root))
                .map(|d| d.count())
                .unwrap_or(0)
        };
        let before = count();
        // The shared test database: the trigger fails only this test's hub, and is dropped
        // before any assert.
        let c = db::open_default().unwrap();
        let trigger = format!("fail_task_write_{}", util::now_ms());
        let key = db::key(&root).replace('\'', "''");
        c.execute_batch(&format!(
            "CREATE TRIGGER {trigger} BEFORE UPDATE ON tasks WHEN OLD.hub = '{key}'
             BEGIN SELECT RAISE(ABORT, 'injected'); END"
        ))
        .unwrap();
        let r = add_intent_with(&root, "cli", "t-0001", "one", None, None, runner::enqueue);
        c.execute_batch(&format!("DROP TRIGGER {trigger}")).unwrap();
        let e = r.unwrap_err();
        assert!(e.0 == 500 && e.1.contains("injected"), "{e:?}");
        assert_eq!(count(), before, "the intent folder was left behind");
        assert_eq!(runner::load(&root, "one"), Ok(None));
    }

    /// A follow-up is a child in its parent's task, queued, with the seed as `ci-failure.md`,
    /// which Plan lists as an input.
    #[test]
    fn add_followup_is_a_seeded_child_in_the_task() {
        let root = tmp("followup");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let parent = add_intent(&root, "cli", "t-0001", "fix it", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let out = add_followup(
            &root,
            "board",
            &parent,
            "Fix CI",
            Some("# CI failure\nrust failed\n"),
        )
        .unwrap();
        let id = out["id"].as_str().unwrap().to_owned();
        assert_eq!(out["parent"], parent.as_str());
        assert_eq!(out["task"], "t-0001");
        let dir = intent::intent_dir(&root, &id);
        assert_eq!(
            std::fs::read_to_string(dir.join("ci-failure.md")).unwrap(),
            "# CI failure\nrust failed\n"
        );
        assert_eq!(runner::load(&root, &id).unwrap().unwrap().state, "queued");
        let t = load(&root, "t-0001").unwrap();
        assert!(t["intents"].as_array().unwrap().contains(&json!(id)));
        let brief = intent::next(&root, "cli", Some(&id)).unwrap();
        assert!(
            brief["inputs"].to_string().contains("ci-failure.md"),
            "{brief}"
        );
        // No seed: no file. Not in a task: refused.
        let plain = add_followup(&root, "board", &parent, "Again", None).unwrap();
        assert!(!intent::intent_dir(&root, plain["id"].as_str().unwrap())
            .join("ci-failure.md")
            .exists());
        let loose = intent::start(&root, "cli", "loose", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            add_followup(&root, "board", &loose, "x", None)
                .unwrap_err()
                .0,
            409
        );
        assert_eq!(
            add_followup(&root, "board", "nope", "x", None)
                .unwrap_err()
                .0,
            404
        );
    }

    /// P3b AC17: an intent row has stage, status, repos and runner; a broken state reads
    /// `"status": "unreadable"`.
    #[test]
    fn task_detail_rows_and_unreadable() {
        let root = tmp("detail");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let one = add_intent(&root, "cli", "t-0001", "one", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let two = add_intent(&root, "cli", "t-0001", "two", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(
            intent::intent_dir(&root, &two).join("state.json"),
            "{broken",
        )
        .unwrap();
        let d = detail(&root, "t-0001").unwrap();
        let rows = d["intents_detail"].as_array().unwrap();
        let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();
        let a = row(&one);
        assert_eq!(
            (&a["title"], &a["stage"], &a["status"], &a["repos"]),
            (&json!("one"), &json!("plan"), &json!("pending"), &json!([]))
        );
        assert!(a.get("runner").is_some());
        assert_eq!(
            row(&two),
            json!({"id": two, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null})
        );
        assert_eq!(detail(&root, "t-0404").unwrap_err().0, 404);
    }

    /// R5: a blocked run's row carries its block info; any other row has a null `runner_block`.
    #[test]
    fn intent_rows_runner_block_only_when_blocked() {
        let root = tmp("runner-block");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        let id = |title: &str| {
            add_intent(&root, "cli", "t-0001", title, None).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (blocked, queued) = (id("blocked"), id("queued"));
        for (i, state) in [(&blocked, "blocked"), (&queued, "queued")] {
            runner::update(&root, i, |_| -> Result<runner::Run, ()> {
                runner::Run::from_json(&json!({"state": state, "stage": "plan", "queued_at": 1,
                    "reason": "stage_timeout 30m exceeded"}))
                .map_err(|_| ())
            })
            .unwrap()
            .unwrap();
        }
        let d = detail(&root, "t-0001").unwrap();
        let rows = d["intents_detail"].as_array().unwrap();
        let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();
        let b = row(&blocked);
        assert_eq!(
            (&b["runner_block"]["kind"], &b["runner_block"]["timeout"]),
            (&json!("stage_timeout"), &json!("30m"))
        );
        assert_eq!(row(&queued)["runner_block"], Value::Null);
    }

    /// P3 AC2: `list` carries the same per-intent rows as `detail`, unreadable ones included.
    #[test]
    fn list_rows_match_detail() {
        let root = tmp("list-rows");
        new(&root, "a", "", TaskType::Feature, vec![]).unwrap();
        add_intent(&root, "cli", "t-0001", "one", None).unwrap();
        let two = add_intent(&root, "cli", "t-0001", "two", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(
            intent::intent_dir(&root, &two).join("state.json"),
            "{broken",
        )
        .unwrap();

        let listed = list(&root).unwrap()[0]["intents_detail"].clone();

        assert_eq!(listed, detail(&root, "t-0001").unwrap()["intents_detail"]);
        assert_eq!(
            listed[1],
            json!({"id": two, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null})
        );
    }

    #[test]
    fn task_type_round_trips_through_new_list_and_show() {
        let root = tmp("type");

        new(&root, "crash", "", TaskType::Bug, vec![]).unwrap();
        new(&root, "login", "", TaskType::Story, vec![]).unwrap();

        let types: Vec<Value> = list(&root)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].clone())
            .collect();
        assert_eq!(types, [json!("bug"), json!("story")]);
        assert_eq!(show(&root, "t-0001").unwrap()["type"], "bug");
    }

    /// Rows written before `type` existed are not backfilled: they read back untyped.
    #[test]
    fn task_type_absent_on_legacy_rows() {
        let root = tmp("type-legacy");
        write(
            &root,
            &json!({"id": "t-0001", "title": "old", "status": "New", "intents": []}),
        )
        .unwrap();

        let listed = list(&root).unwrap();

        assert!(listed[0].get("type").is_none(), "{listed}");
        assert!(show(&root, "t-0001").unwrap().get("type").is_none());
    }

    #[test]
    fn task_type_parse_accepts_the_three_types_only() {
        for t in [TaskType::Feature, TaskType::Story, TaskType::Bug] {
            assert_eq!(TaskType::parse(t.as_str()), Ok(t));
        }
        assert_eq!(TaskType::default(), TaskType::Feature);
        let e = TaskType::parse("epic").unwrap_err();
        assert_eq!(e.0, 400);
        assert!(
            e.1.contains("epic") && e.1.contains("feature, story or bug"),
            "{}",
            e.1
        );
    }

    #[test]
    fn description_limit_counts_bytes_and_only_new_text() {
        let root = tmp("limit");
        let at = "\u{1ec7}".repeat(DESCRIPTION_MAX / 3) + "x";
        assert_eq!(at.len(), DESCRIPTION_MAX);
        let id = new(&root, "T", &at, TaskType::Bug, vec![]).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let over = at.clone() + "y";
        let want = "the description is 65,537 bytes; the limit is 65,536 bytes (64 KiB)";
        for e in [
            new(&root, "T", &over, TaskType::Bug, vec![]).unwrap_err(),
            update(
                &root,
                &id,
                Edit {
                    description: Some(over),
                    ..Edit::default()
                },
            )
            .unwrap_err(),
        ] {
            assert_eq!(e, (400, want.to_owned()));
        }
        assert_eq!(detail(&root, &id).unwrap()["description"], at.as_str());
    }

    /// A board row reads no PR, so it never says there is none.
    #[test]
    fn intent_rows_never_report_no_pr() {
        let hub = intent::tests::at_build("rows");
        intent::tests::set_bases(&hub);
        let wt = crate::changes::worktree_of(&hub, "x", "a");
        std::fs::write(wt.join("n.txt"), "x").unwrap();
        crate::changes::commit_all(&wt, "work", true, &[]).unwrap();
        for stage in ["deploy", "maintain"] {
            let p = intent::intent_dir(&hub, "x").join("state.json");
            let mut st = intent::state(&hub, "x").unwrap();
            for s in &crate::stages::STAGES[..crate::stages::index(stage).unwrap()] {
                st["stages"][s.id] = json!({"status": "approved"});
            }
            std::fs::write(&p, st.to_string()).unwrap();
            intent::tests::write_artifact(&hub, "x", stage);
            intent::report(&hub, "cli", Some("x"), stage).unwrap();
            let row = intent_rows(&hub, &json!(["x"]))[0].clone();
            assert_eq!(
                row["situation"],
                json!({"kind": "waiting_approval", "stage": stage})
            );
        }
    }
}

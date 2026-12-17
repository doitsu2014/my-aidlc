//! Tasks in a hub: `<hub>/.dtech-aidlc/tasks/<id>/task.json` =
//! `{id, title, description, status, repo_hints, intents}`. Status is `New` on create, `Active`
//! once the first intent starts, and `Done` only on an explicit user action (final in P2a).
//! Errors are `(HTTP status, message)`.

use crate::{intent, repos, runner, util};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub type Error = (u16, String);

pub fn tasks_dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("tasks")
}

fn file(root: &Path, id: &str) -> PathBuf {
    tasks_dir(root).join(id).join("task.json")
}

pub(crate) fn load(root: &Path, id: &str) -> Result<Value, Error> {
    let missing = || (404, format!("no task {id}; run dtech-aidlc task list"));
    if !util::valid_id(id) {
        return Err(missing());
    }
    let text = std::fs::read_to_string(file(root, id)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => missing(),
        _ => (500, format!("cannot read task {id}: {e}")),
    })?;
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => Ok(v),
        _ => Err((500, format!("tasks/{id}/task.json is not a valid task"))),
    }
}

fn write(root: &Path, task: &Value) -> Result<(), Error> {
    let id = task["id"].as_str().unwrap_or_default();
    let text = serde_json::to_string_pretty(task).expect("json") + "\n";
    util::write_atomic(&file(root, id), &text)
        .map_err(|e| (500, format!("cannot write task {id}: {e}")))
}

/// Every hint must name a repo in the hub's `repos.json`.
fn check_hints(root: &Path, hints: &[String]) -> Result<(), Error> {
    let known = repos::load_hub(root).map_err(|e| (500, e))?;
    match hints.iter().find(|h| !known.iter().any(|r| &r.name == *h)) {
        Some(h) => Err((400, format!("unknown repo hint {h}; add it to repos.json"))),
        None => Ok(()),
    }
}

fn number(id: &str) -> Option<u64> {
    id.strip_prefix("t-")
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
}

/// Highest existing `t-NNNN` + 1.
fn next_number(root: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(tasks_dir(root)) else {
        return 1;
    };
    rd.flatten()
        .filter_map(|e| number(e.file_name().to_str()?))
        .max()
        .unwrap_or(0)
        + 1
}

pub fn new(
    root: &Path,
    title: &str,
    description: &str,
    hints: Vec<String>,
) -> Result<Value, Error> {
    let title = title.trim();
    if title.is_empty() {
        return Err((400, "a title is required".into()));
    }
    check_hints(root, &hints)?;
    let dir = tasks_dir(root);
    std::fs::create_dir_all(&dir)
        .map_err(|e| (500, format!("cannot create .dtech-aidlc/tasks: {e}")))?;
    let mut n = next_number(root);
    let id = loop {
        let id = format!("t-{n:04}");
        match std::fs::create_dir(dir.join(&id)) {
            Ok(()) => break id,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err((500, format!("cannot create the task folder: {e}"))),
        }
    };
    let task = json!({"id": id, "title": title, "description": description, "status": "New",
                      "repo_hints": hints, "intents": []});
    write(root, &task)?;
    Ok(task)
}

/// All tasks by id, each with `suggest_done`.
pub fn list(root: &Path) -> Result<Value, Error> {
    let Ok(rd) = std::fs::read_dir(tasks_dir(root)) else {
        return Ok(json!([]));
    };
    let mut tasks: Vec<Value> = rd
        .flatten()
        .filter_map(|e| load(root, e.file_name().to_str()?).ok())
        .collect();
    tasks.sort_by_key(|t| number(t["id"].as_str().unwrap_or_default()));
    for t in &mut tasks {
        t["suggest_done"] = json!(suggest_done(root, t));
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
    let mut t = load(root, id)?;
    if t["status"] != "Done" {
        t["status"] = json!("Done");
        write(root, &t)?;
    }
    Ok(t)
}

/// Starts an intent under the task (hints default to the task's) and links it.
pub fn add_intent(
    root: &Path,
    via: &str,
    task_id: &str,
    title: &str,
    hints: Option<Vec<String>>,
) -> Result<Value, Error> {
    add_intent_with(root, via, task_id, title, hints, runner::enqueue)
}

/// `add_intent` with the enqueue step injected. All or nothing (P2c fix 5): when the enqueue or
/// the task write fails, the new intent folder is removed.
// ponytail: the rolled-back intent's `intent.started` telemetry event stays; telemetry is append-only.
fn add_intent_with(
    root: &Path,
    via: &str,
    task_id: &str,
    title: &str,
    hints: Option<Vec<String>>,
    enqueue: fn(&Path, &str, i64) -> Result<runner::Run, String>,
) -> Result<Value, Error> {
    let mut t = load(root, task_id)?;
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
    let out = intent::start_in_task(root, via, title, None, Some((task_id, hints)))
        .map_err(|e| (500, e))?;
    let id = out["id"].as_str().unwrap_or_default().to_owned();
    let linked = enqueue(root, &id, util::now_ms())
        .map_err(|e| (500, e))
        .and_then(|_| {
            if !t["intents"].is_array() {
                t["intents"] = json!([]);
            }
            t["intents"].as_array_mut().expect("array").push(json!(id));
            if t["status"] == "New" {
                t["status"] = json!("Active");
            }
            write(root, &t)
        });
    if let Err(e) = linked {
        let _ = std::fs::remove_dir_all(intent::intent_dir(root, &id));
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
    let rows: Vec<Value> = t["intents"]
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
                json!({"id": i, "title": s["title"], "stage": cur, "status": status, "repos": repos, "runner": runner::view(root, i)["state"]})
            }
            Err(_) => json!({"id": i, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null}),
        })
        .collect();
    t["intents_detail"] = rows.into();
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-task-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d
    }

    #[test]
    fn next_id_skips_existing() {
        let root = tmp("ids");
        assert_eq!(new(&root, "a", "", vec![]).unwrap()["id"], "t-0001");
        std::fs::create_dir_all(tasks_dir(&root).join("t-0007")).unwrap();
        std::fs::create_dir_all(tasks_dir(&root).join("notes")).unwrap();
        assert_eq!(new(&root, "b", "", vec![]).unwrap()["id"], "t-0008");
        assert_eq!(
            new(&root, "  ", "", vec![]),
            Err((400, "a title is required".into()))
        );
        let e = new(&root, "c", "", vec!["nope".into()]).unwrap_err();
        assert_eq!(e.0, 400);
        assert!(
            e.1.contains("nope") && e.1.contains("repos.json"),
            "{}",
            e.1
        );
        assert!(!tasks_dir(&root).join("t-0009").exists());
    }

    #[test]
    fn show_repairs_missing_intent_link() {
        let root = tmp("repair");
        new(&root, "a", "", vec![]).unwrap();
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
        new(&root, "a", "", vec![]).unwrap();
        let count = || {
            std::fs::read_dir(intent::intents_dir(&root))
                .map(|d| d.count())
                .unwrap_or(0)
        };
        let before = count();
        let e = add_intent_with(&root, "cli", "t-0001", "one", None, |_, _, _| {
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

    /// P3b AC17: an intent row has stage, status, repos and runner; a broken state reads
    /// `"status": "unreadable"`.
    #[test]
    fn task_detail_rows_and_unreadable() {
        let root = tmp("detail");
        new(&root, "a", "", vec![]).unwrap();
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
}

//! The intent state machine. One folder per intent under `.dtech-aidlc/intents/<id>/`:
//! `state.json` plus one artifact per stage. Every change is appended to the intent's
//! history and recorded as a telemetry event (trace = intent, span = stage).
//!
//! `start`, `status`, `next` and `report` serve the CLI and the MCP server. The gates
//! (`approve`, `reject`, `skip`, `close`) are CLI only: a human decides.

use crate::stages::{self, Stage, STAGES};
use crate::{artifact, config, telemetry, util};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

const PENDING: &str = "pending";
const READY: &str = "ready";
const APPROVED: &str = "approved";
const SKIPPED: &str = "skipped";
pub const DONE: &str = "done";
pub const CLOSED: &str = "closed";

pub fn intents_dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("intents")
}

pub fn intent_dir(root: &Path, id: &str) -> PathBuf {
    intents_dir(root).join(id)
}

fn load(root: &Path, id: &str) -> Result<Value, String> {
    if !util::valid_id(id) {
        return Err(format!("invalid intent id: {id}"));
    }
    let p = intent_dir(root, id).join("state.json");
    let text = std::fs::read_to_string(&p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            format!("no intent {id}; run `dtech-aidlc status` to list intents")
        }
        _ => format!("cannot read {}: {e}", util::rel(root, &p)),
    })?;
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v["stages"].is_object() => Ok(v),
        _ => Err(format!("{} is not a valid intent state", util::rel(root, &p))),
    }
}

// ponytail: no file lock; two writers racing on one intent can lose an update. Add a lock
// file if CLI and MCP ever write the same intent at the same moment in practice.
fn save(root: &Path, st: &mut Value) -> Result<(), String> {
    st["stage"] = json!(current(st));
    let p = intent_dir(root, &id_of(st)).join("state.json");
    let text = serde_json::to_string_pretty(st).expect("json") + "\n";
    util::write_atomic(&p, &text).map_err(|e| format!("cannot write {}: {e}", util::rel(root, &p)))
}

fn id_of(st: &Value) -> String {
    st["id"].as_str().unwrap_or_default().to_owned()
}

fn status_of<'a>(st: &'a Value, stage: &str) -> &'a str {
    st["stages"][stage]["status"].as_str().unwrap_or(PENDING)
}

/// `closed` if a human closed the intent; else the first stage that is neither approved nor
/// skipped, or `done`.
pub fn current(st: &Value) -> &'static str {
    if st["closed"].is_object() {
        return CLOSED;
    }
    STAGES
        .iter()
        .find(|s| !matches!(status_of(st, s.id), APPROVED | SKIPPED))
        .map_or(DONE, |s| s.id)
}

fn position(st: &Value) -> usize {
    stages::index(current(st)).unwrap_or(STAGES.len())
}

fn stage(id: &str) -> Result<&'static Stage, String> {
    stages::get(id).ok_or_else(|| format!("unknown stage {id}; stages: {}", stages::ids()))
}

fn log(st: &mut Value, via: &str, action: &str, stage: &str, note: Option<&str>) {
    let mut e = json!({
        "at": util::now_iso(), "action": action, "stage": stage,
        "by": util::who(), "via": via, "origin": util::origin(),
    });
    if let Some(n) = note {
        e["note"] = json!(n);
    }
    if !st["history"].is_array() {
        st["history"] = json!([]);
    }
    st["history"].as_array_mut().expect("array").push(e);
}

/// Runs one operation and records its telemetry event. Events carry ids, names and timings
/// only: never titles, notes or artifact text.
fn traced(
    root: &Path,
    via: &str,
    event: &str,
    id: Option<&str>,
    stage: Option<&str>,
    f: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    let t0 = Instant::now();
    let r = f();
    let ok = r.as_ref().ok();
    let id = ok.and_then(|v| v["id"].as_str()).or(id).filter(|i| util::valid_id(i));
    let stage = stage.or(ok.and_then(|v| v["stage"].as_str())).and_then(stages::get);
    let mut m = Map::new();
    m.insert("event".into(), json!(event));
    if let Some(id) = id {
        m.insert("trace_id".into(), json!(id));
    }
    if let Some(s) = stage {
        if let Some(id) = id {
            m.insert("span_id".into(), json!(format!("{id}/{}", s.id)));
        }
        m.insert("stage".into(), json!(s.id));
        m.insert("agent".into(), json!(s.agent));
        if let Ok((model, _)) = config::model_for(root, s.agent) {
            m.insert("model".into(), json!(model));
        }
    }
    m.insert("via".into(), json!(via));
    m.insert("origin".into(), json!(util::origin()));
    m.insert("outcome".into(), json!(if r.is_ok() { "ok" } else { "error" }));
    m.insert("ms".into(), json!(t0.elapsed().as_millis() as u64));
    telemetry::record(root, m);
    r
}

fn all(root: &Path) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(intents_dir(root)) else {
        return vec![];
    };
    let mut v: Vec<Value> = rd
        .flatten()
        .filter_map(|e| load(root, e.file_name().to_str()?).ok())
        .collect();
    v.sort_by(|a, b| a["created"].as_str().cmp(&b["created"].as_str()));
    v
}

/// The given id, or the only open intent.
fn resolve(root: &Path, id: Option<&str>) -> Result<String, String> {
    if let Some(id) = id {
        return Ok(id.to_owned());
    }
    let open: Vec<String> = all(root)
        .iter()
        .filter(|s| !matches!(current(s), DONE | CLOSED))
        .map(id_of)
        .collect();
    match open.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(
            "no open intent; start one with /dtech-aidlc-plan <idea> or dtech-aidlc start \"<idea>\""
                .into(),
        ),
        many => Err(format!("several open intents ({}); pass an intent id", many.join(", "))),
    }
}

/// Start a new intent at the plan stage.
pub fn start(root: &Path, via: &str, title: &str, parent: Option<&str>) -> Result<Value, String> {
    traced(root, via, "intent.started", None, Some("plan"), || {
        let title = title.trim();
        if title.is_empty() {
            return Err("a title is required".into());
        }
        if let Some(p) = parent {
            load(root, p)?;
        }
        let dir = intents_dir(root);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create .dtech-aidlc/intents: {e}"))?;
        let base = util::slug(title);
        let mut id = base.clone();
        for n in 2.. {
            match std::fs::create_dir(dir.join(&id)) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => id = format!("{base}-{n}"),
                Err(e) => return Err(format!("cannot create the intent folder: {e}")),
            }
        }
        let stages: Map<String, Value> = STAGES
            .iter()
            .map(|s| (s.id.to_owned(), json!({ "status": PENDING })))
            .collect();
        let mut st = json!({
            "id": id, "title": title, "parent": parent, "created": util::now_iso(),
            "stage": "plan", "stages": stages, "history": [],
        });
        log(&mut st, via, "start", "plan", None);
        save(root, &mut st)?;
        Ok(json!({
            "id": id, "title": title, "parent": parent, "stage": "plan",
            "action": format!("Run /dtech-aidlc-plan {id}: the dtech-aidlc-planner subagent writes intent.md."),
        }))
    })
}

/// All intents, or one intent in full.
pub fn status(root: &Path, id: Option<&str>) -> Result<Value, String> {
    let Some(id) = id else {
        let intents: Vec<Value> = all(root)
            .iter()
            .map(|st| {
                let cur = current(st);
                let status = if matches!(cur, DONE | CLOSED) { cur } else { status_of(st, cur) };
                json!({"id": st["id"], "stage": cur, "status": status, "title": st["title"]})
            })
            .collect();
        return Ok(json!({ "intents": intents }));
    };
    let st = load(root, id)?;
    let dir = intent_dir(root, id);
    let rows: Vec<Value> = STAGES
        .iter()
        .map(|s| {
            let p = dir.join(s.artifact);
            let e = &st["stages"][s.id];
            json!({
                "stage": s.id,
                "status": status_of(&st, s.id),
                "artifact": if p.is_file() { util::rel(root, &p) } else { "-".into() },
                "note": e["note"].as_str().or(e["reason"].as_str()).unwrap_or(""),
            })
        })
        .collect();
    Ok(json!({
        "id": id, "title": st["title"], "parent": st["parent"], "stage": current(&st),
        "stages": rows, "history": st["history"], "action": brief(root, &st)?["action"],
    }))
}

/// The brief for the current stage: agent, model, inputs, output, template, action.
pub fn next(root: &Path, via: &str, id: Option<&str>) -> Result<Value, String> {
    traced(root, via, "stage.next", id, None, || {
        let id = resolve(root, id)?;
        brief(root, &load(root, &id)?)
    })
}

fn brief(root: &Path, st: &Value) -> Result<Value, String> {
    let id = id_of(st);
    let title = st["title"].as_str().unwrap_or_default();
    let cur = current(st);
    if cur == CLOSED {
        return Ok(json!({
            "id": id, "title": title, "stage": CLOSED, "reason": st["closed"]["reason"],
            "action": format!("Closed. If work remains, start a new loop with /dtech-aidlc-plan --parent {id} <idea>."),
        }));
    }
    let Some(s) = stages::get(cur) else {
        return Ok(json!({
            "id": id, "title": title, "stage": DONE,
            "action": format!("All stages are approved or skipped. Start the next loop with /dtech-aidlc-plan --parent {id} <idea>."),
        }));
    };
    let status = status_of(st, cur);
    let (model, source) = config::model_for(root, s.agent)?;
    let dir = intent_dir(root, &id);
    let parent = st["parent"].as_str().filter(|p| util::valid_id(p));
    let inputs: Vec<String> = s
        .inputs
        .iter()
        .filter_map(|i| {
            let p = match *i {
                "@CLAUDE.md" => root.join("CLAUDE.md"),
                "@lessons" => root.join(".dtech-aidlc").join("lessons.md"),
                other => match other.strip_prefix("@parent/") {
                    Some(f) => intent_dir(root, parent?).join(f),
                    None => dir.join(other),
                },
            };
            p.is_file().then(|| util::rel(root, &p))
        })
        .collect();
    let output = util::rel(root, &dir.join(s.artifact));
    let action = if status == READY {
        format!("{output} is ready for review. A human runs: dtech-aidlc approve {id} {cur}   or   dtech-aidlc reject {id} {cur} --note \"...\"")
    } else {
        format!(
            "Run {} {id}: the {} subagent writes {output}, then call report for {id} {cur}.",
            s.command(),
            s.agent
        )
    };
    Ok(json!({
        "id": id, "title": title, "stage": cur, "status": status,
        "agent": s.agent, "model": model, "model_source": source, "command": s.command(),
        "inputs": inputs, "output": output, "headings": s.headings(),
        "note": st["stages"][cur]["note"],
        "template": s.template.replace("{{title}}", title),
        "action": action,
    }))
}

/// Check the current stage's artifact and mark it ready for human review.
pub fn report(root: &Path, via: &str, id: Option<&str>, stage_id: &str) -> Result<Value, String> {
    traced(root, via, "stage.reported", id, Some(stage_id), || {
        let id = resolve(root, id)?;
        let mut st = load(root, &id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        let path = intent_dir(root, &id).join(s.artifact);
        let rel = util::rel(root, &path);
        let text = std::fs::read_to_string(&path)
            .map_err(|_| format!("{rel} does not exist; write it first"))?;
        let problems = artifact::check(&text, &s.headings());
        if !problems.is_empty() {
            return Err(format!("{rel} is incomplete:\n- {}", problems.join("\n- ")));
        }
        st["stages"][s.id]["status"] = json!(READY);
        log(&mut st, via, "report", s.id, None);
        save(root, &mut st)?;
        Ok(json!({
            "id": id, "stage": s.id, "status": READY, "artifact": rel,
            "action": format!("A human reviews {rel} and runs: dtech-aidlc approve {id} {}   or   dtech-aidlc reject {id} {} --note \"...\"", s.id, s.id),
        }))
    })
}

/// Human gate: accept the current stage's reported artifact.
pub fn approve(root: &Path, id: &str, stage_id: &str, note: Option<&str>) -> Result<Value, String> {
    traced(root, "cli", "gate.approved", Some(id), Some(stage_id), || {
        let mut st = load(root, id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        let status = status_of(&st, s.id);
        if status != READY {
            return Err(format!("{} is {status}; its artifact must be reported first", s.id));
        }
        let mut entry = json!({"status": APPROVED, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
        if let Some(n) = note {
            entry["note"] = json!(n);
        }
        st["stages"][s.id] = entry;
        log(&mut st, "cli", "approve", s.id, note);
        save(root, &mut st)?;
        let next = brief(root, &st)?;
        Ok(json!({"id": id, "stage": s.id, "status": APPROVED, "next": next["stage"], "action": next["action"]}))
    })
}

/// Human gate: send a stage back with a note. Every later stage returns to pending too;
/// artifacts stay on disk for the agent to revise.
pub fn reject(root: &Path, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    traced(root, "cli", "gate.rejected", Some(id), Some(stage_id), || {
        let note = note.trim();
        if note.is_empty() {
            return Err("reject needs a note that says what to change".into());
        }
        let mut st = load(root, id)?;
        if current(&st) == CLOSED {
            return Err(format!("{id} is closed"));
        }
        let s = stage(stage_id)?;
        let idx = stages::index(s.id).expect("known stage");
        if idx > position(&st) {
            return Err(format!("{} is not reached yet; {id} is at stage {}", s.id, current(&st)));
        }
        if status_of(&st, s.id) == PENDING {
            return Err(format!("{} has nothing to reject yet", s.id));
        }
        st["stages"][s.id] = json!({"status": PENDING, "note": format!("rejected: {note}")});
        let mut reset = Vec::new();
        for later in &STAGES[idx + 1..] {
            if status_of(&st, later.id) != PENDING {
                reset.push(later.id);
            }
            st["stages"][later.id] = json!({ "status": PENDING });
        }
        log(&mut st, "cli", "reject", s.id, Some(note));
        save(root, &mut st)?;
        Ok(json!({
            "id": id, "stage": s.id, "status": PENDING, "reset": reset,
            "action": format!("Rerun {} {id}; the agent reads the note and revises {}.", s.command(), s.artifact),
        }))
    })
}

/// Human gate: skip the current stage, with a reason.
pub fn skip(root: &Path, id: &str, stage_id: &str, reason: &str) -> Result<Value, String> {
    traced(root, "cli", "stage.skipped", Some(id), Some(stage_id), || {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("skip needs a reason".into());
        }
        let mut st = load(root, id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        st["stages"][s.id] = json!({"status": SKIPPED, "reason": reason, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
        log(&mut st, "cli", "skip", s.id, Some(reason));
        save(root, &mut st)?;
        let next = brief(root, &st)?;
        Ok(json!({"id": id, "stage": s.id, "status": SKIPPED, "next": next["stage"], "action": next["action"]}))
    })
}

/// Human gate: close the intent at any stage, with a reason. Stage statuses and artifacts
/// stay as they are; a closed intent takes no more gates.
pub fn close(root: &Path, id: &str, reason: &str) -> Result<Value, String> {
    traced(root, "cli", "intent.closed", Some(id), None, || {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("close needs a reason".into());
        }
        let mut st = load(root, id)?;
        let cur = current(&st);
        if cur == CLOSED {
            return Err(format!("{id} is already closed"));
        }
        st["closed"] = json!({"reason": reason, "at_stage": cur, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
        log(&mut st, "cli", "close", cur, Some(reason));
        save(root, &mut st)?;
        let next = brief(root, &st)?;
        Ok(json!({"id": id, "stage": CLOSED, "at_stage": cur, "action": next["action"]}))
    })
}

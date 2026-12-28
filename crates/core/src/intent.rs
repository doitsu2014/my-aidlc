//! The intent state machine. One folder per intent under `.dtech-aidlc/intents/<id>/`:
//! `state.json` plus one artifact per stage. Every change is appended to the intent's
//! history and recorded as a telemetry event (trace = intent, span = stage).
//!
//! `start`, `status`, `next` and `report` serve the CLI and the MCP server. The gates
//! (`approve`, `reject`, `back`, `skip`, `close`) are CLI only: a human decides. Claude runs a
//! gate only through `decide`, after the user answered a question; history records `via: ask`.

use crate::ai_caps::{self, Sees};
use crate::extension::{self, Layer, Source};
use crate::stages::{self, Stage, STAGES};
use crate::state_file::{self, file_hash, Change};
use crate::{
    artifact, ask, changes, config, github, images, proof, repos, runner, task, telemetry, util,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) const PENDING: &str = "pending";
pub(crate) const READY: &str = "ready";
pub(crate) const APPROVED: &str = "approved";
pub(crate) const SKIPPED: &str = "skipped";
pub const DONE: &str = "done";
pub const CLOSED: &str = "closed";

pub fn intents_dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("intents")
}

pub fn intent_dir(root: &Path, id: &str) -> PathBuf {
    intents_dir(root).join(id)
}

/// The intent's `state.json`, for the hub runner and HTTP.
pub fn state(root: &Path, id: &str) -> Result<Value, String> {
    state_file::read(root, id)
}

/// Appends the runner's `blocked` entry (`via: runner`, the reason as its note) to the intent's
/// history, so every block stays visible after a retry clears the runner's reason.
pub fn record_block(root: &Path, id: &str, stage: &str, reason: &str) -> Result<(), String> {
    state_file::change(root, id, |st| {
        log(st, "runner", "blocked", stage, Some(reason));
        Ok(Change::save(()))
    })
    .map(|_| ())
}

/// Appends what `person` confirmed for the runner (`run`, `retry` or `pause`), proposed by the
/// Assistant, to the intent's history.
pub(crate) fn record_person_action(
    root: &Path,
    id: &str,
    action: &str,
    person: &str,
) -> Result<(), String> {
    state_file::change(root, id, |st| {
        let stage = current(st);
        log(st, "assistant", action, stage, None);
        if let Some(entry) = st["history"].as_array_mut().and_then(|h| h.last_mut()) {
            entry["by"] = json!(person);
        }
        Ok(Change::save(()))
    })
    .map(|_| ())
}

/// The stage's snapshot policy, else the current config value (an intent from before the hub
/// had `gates`), else none (Mode 1).
pub fn effective_policy(root: &Path, st: &Value, stage: &str) -> Result<Option<String>, String> {
    match st["stages"][stage]["policy"].as_str() {
        Some(p) => Ok(Some(p.to_owned())),
        None => Ok(config::gate_policy(root, stage)?.map(str::to_owned)),
    }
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

pub(crate) fn log(st: &mut Value, via: &str, action: &str, stage: &str, note: Option<&str>) {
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
pub(crate) fn traced(
    root: &Path,
    via: &str,
    event: &str,
    id: Option<&str>,
    stage: Option<&str>,
    f: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    let t0 = Instant::now();
    let r = f();
    // A failed command on an intent that does not exist leaves no event (no "ghost" intent).
    if let (Err(_), Some(i)) = (&r, id) {
        if !util::valid_id(i) || !intent_dir(root, i).join("state.json").is_file() {
            return r;
        }
    }
    let ok = r.as_ref().ok();
    let id = ok
        .and_then(|v| v["id"].as_str())
        .or(id)
        .filter(|i| util::valid_id(i));
    let stage = stage
        .or(ok.and_then(|v| v["stage"].as_str()))
        .and_then(stages::get);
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
    m.insert(
        "outcome".into(),
        json!(if r.is_ok() { "ok" } else { "error" }),
    );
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
        .filter_map(|e| state_file::read(root, e.file_name().to_str()?).ok())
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
    start_in_task(root, via, title, parent, None)
}

/// `start`, optionally under a hub task: `Some((task, hints))` adds `task`, `repo_hints` and
/// `repos: []` to the state. With `None` the state shape is exactly `start`'s.
pub fn start_in_task(
    root: &Path,
    via: &str,
    title: &str,
    parent: Option<&str>,
    task: Option<(&str, Vec<String>)>,
) -> Result<Value, String> {
    traced(root, via, "intent.started", None, Some("plan"), || {
        let title = title.trim();
        if title.is_empty() {
            return Err("a title is required".into());
        }
        if let Some(p) = parent {
            state_file::read(root, p)?;
        }
        let dir = intents_dir(root);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create .dtech-aidlc/intents: {e}"))?;
        let base = util::slug(title);
        let mut id = base.clone();
        for n in 2.. {
            match std::fs::create_dir(dir.join(&id)) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    id = format!("{base}-{n}")
                }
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
        if let Some((t, hints)) = &task {
            st["task"] = json!(t);
            st["repo_hints"] = json!(hints);
            st["repos"] = json!([]);
        }
        log(&mut st, via, "start", "plan", None);
        if let Err(e) = state_file::create(root, &id, &mut st) {
            let _ = std::fs::remove_dir(dir.join(&id));
            return Err(e);
        }
        let mut out = json!({
            "id": id, "title": title, "parent": parent, "stage": "plan",
            "action": format!("Run /dtech-aidlc-plan {id}: the dtech-aidlc-planner subagent writes intent.md."),
        });
        if let Some((t, _)) = task {
            out["task"] = json!(t);
        }
        Ok(out)
    })
}

/// All intents, or one intent in full.
pub fn status(root: &Path, id: Option<&str>) -> Result<Value, String> {
    let Some(id) = id else {
        let intents: Vec<Value> = all(root)
            .iter()
            .map(|st| {
                let cur = current(st);
                let status = if matches!(cur, DONE | CLOSED) {
                    cur
                } else {
                    status_of(st, cur)
                };
                json!({"id": st["id"], "stage": cur, "status": status, "title": st["title"]})
            })
            .collect();
        return Ok(json!({ "intents": intents }));
    };
    let st = state_file::read(root, id)?;
    let dir = intent_dir(root, id);
    let rows: Vec<Value> = STAGES
        .iter()
        .map(|s| {
            let p = dir.join(s.artifact);
            let e = &st["stages"][s.id];
            let mut row = json!({
                "stage": s.id,
                "status": status_of(&st, s.id),
                "artifact": if p.is_file() { util::rel(root, &p) } else { "-".into() },
                "note": e["note"].as_str().or(e["reason"].as_str())
                    .unwrap_or(if e["stale"] == true { "stale" } else { "" }),
            });
            for (k, v) in [("policy", &e["policy"]), ("revision", row_revision(&st, s))] {
                if v.is_string() {
                    row[k] = v.clone();
                }
            }
            if ext_stale(root, &st, s) {
                row["ext_stale"] = json!(true);
                if row["note"] == "" {
                    row["note"] = json!("stale: extensions changed");
                }
            }
            row
        })
        .collect();
    // A hub with invalid extensions still shows its status (D6); Mode 1 fails as in 2.17.0.
    let (action, ext_err) = match brief(root, &st) {
        Ok(b) => (b["action"].clone(), None),
        Err(e) if e.starts_with(EXT_INVALID) && hub_rules(root, &st) => (
            json!(format!(
                "Blocked: {e} Fix the extension; no side wins automatically."
            )),
            Some(e),
        ),
        Err(e) => return Err(e),
    };
    let mut out = json!({
        "id": id, "title": st["title"], "parent": st["parent"], "stage": current(&st),
        "stages": rows, "history": st["history"], "action": action,
    });
    if let Some(e) = ext_err {
        out["extension_error"] = json!(e);
    }
    if ask::pending(root, id).is_some() {
        out["pending_questions"] = json!(true);
    }
    for k in ["task", "repo_hints", "repos", "model", "closed"] {
        if let Some(v) = st.get(k) {
            out[k] = v.clone();
        }
    }
    Ok(out)
}

/// The revision a reviewer decides on (spec D9): Build's `review_revision` (plan plus
/// implementation), else the stage's reported `revision`.
/// The revision a gate decision on `stage_id` binds to: the one its row records, if any.
pub fn gate_revision(st: &Value, stage_id: &str) -> Option<String> {
    let s = stage(stage_id).ok()?;
    row_revision(st, s)
        .as_str()
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
}

fn row_revision<'a>(st: &'a Value, s: &Stage) -> &'a Value {
    let e = &st["stages"][s.id];
    if s.id == "build" {
        &e["review_revision"]
    } else {
        &e["revision"]
    }
}

/// One stage's artifact for the board viewer: `{stage, path, revision, text, opened}`; `text` and
/// `opened` (the version of that text) are null when the file does not exist.
pub fn artifact(root: &Path, id: &str, stage_id: &str) -> Result<Value, String> {
    let s = stage(stage_id)?;
    let st = state_file::read(root, id)?;
    let p = intent_dir(root, id).join(s.artifact);
    let text = std::fs::read_to_string(&p).ok();
    let opened = text.as_ref().map(|t| util::fingerprint(t.as_bytes()));
    Ok(
        json!({"stage": s.id, "path": util::rel(root, &p), "revision": row_revision(&st, s),
              "text": text, "opened": opened}),
    )
}

/// `(model, source)` for the runner's top-level session of this intent (`agent` is the loop
/// manager, releaser or operator): the intent's model (source `intent`) over `config::model_for`.
/// Stage agents the session calls keep their configured models (`spawn::agents_json`).
pub fn model_for(root: &Path, st: &Value, agent: &str) -> Result<(String, &'static str), String> {
    match st["model"].as_str() {
        Some(m) => Ok((m.to_owned(), "intent")),
        None => config::model_for(root, agent),
    }
}

/// Sets (or with `default`, clears) the model of the intent's later runner sessions (the
/// top-level session only; stage agents keep their configured models): the next stage or
/// retry, never the running one. A change is logged in the history as `model`.
/// `model` is an alias (`opus`, `sonnet`, `haiku`, `fable`, `inherit` = the AI profile's default)
/// or a model id; anything else is an `invalid model` error.
pub fn set_model(root: &Path, via: &str, id: &str, model: &str) -> Result<Value, String> {
    if !crate::ai::valid_model_id(model) {
        return Err(format!(
            "invalid model {model}; use opus, sonnet, haiku, fable, inherit, a model id such as claude-opus-5-5, or default"
        ));
    }
    let new = (model != "default").then(|| json!(model));
    state_file::change::<_, String>(root, id, |st| {
        if st.get("model") == new.as_ref() {
            return Ok(Change::nothing(()));
        }
        if let Some(o) = st.as_object_mut() {
            match &new {
                Some(m) => o.insert("model".into(), m.clone()),
                None => o.remove("model"),
            };
        }
        let cur = current(st);
        log(st, via, "model", cur, Some(model));
        Ok(Change::save(()))
    })?;
    Ok(json!({"id": id, "model": new}))
}

/// The intent's current stage, `done` or `closed`.
pub fn current_of(root: &Path, id: &str) -> Result<&'static str, String> {
    Ok(current(&state_file::read(root, id)?))
}

/// Ids of the intents whose state names `task`.
pub fn in_task(root: &Path, task: &str) -> Vec<String> {
    all(root)
        .iter()
        .filter(|st| st["task"] == task)
        .map(id_of)
        .collect()
}

/// The brief for the current stage: agent, model, inputs, output, template, action.
pub fn next(root: &Path, via: &str, id: Option<&str>) -> Result<Value, String> {
    traced(root, via, "stage.next", id, None, || {
        let id = resolve(root, id)?;
        let st = state_file::read(root, &id)?;
        if hub_rules(root, &st) && takes_screenshots(current(&st)) {
            proof::prepare(root, &id, current(&st))?;
        }
        brief(root, &st)
    })
}

/// The stages whose agents may run the UI and save screenshots in `proof_dir`.
pub(crate) fn takes_screenshots(stage: &str) -> bool {
    matches!(stage, "build" | "test")
}

/// Records each frozen repo's base commit (D5) where it is missing; never overwrites one. An
/// existing base that is not 40-hex blocks the run and is never passed to git.
pub fn record_bases(root: &Path, id: &str) -> Result<(), String> {
    state_file::change(root, id, |st| {
        let all = repos::load_hub(root)?;
        let mut changed = false;
        for row in st["repos"].as_array_mut().into_iter().flatten() {
            let name = row["name"].as_str().unwrap_or_default().to_owned();
            match row_base(row) {
                Some(b) if extension::valid_base(&b) => {}
                Some(_) => return Err(format!("repo {name}: invalid base commit in state.json")),
                None => {
                    let r = all
                        .iter()
                        .find(|r| r.name == name)
                        .ok_or(format!("frozen repo {name} is not in repos.json"))?;
                    row["base"] = json!(crate::worktree::base_commit(root, id, r)?);
                    changed = true;
                }
            }
        }
        Ok(if changed {
            Change::save(())
        } else {
            Change::nothing(())
        })
    })
    .map(|_| ())
}

/// Stores each repo's last commit known to be on its remote branch (`repos[].pushed`), so work
/// still counts as pushed after a squash merge deletes the remote branch.
pub fn record_pushed(root: &Path, id: &str, pushed: &[(String, String)]) -> Result<(), String> {
    if pushed.is_empty() {
        return Ok(());
    }
    state_file::change(root, id, |st| {
        set_pushed(st, pushed);
        Ok(Change::save(()))
    })
    .map(|_| ())
}

fn set_pushed(st: &mut Value, pushed: &[(String, String)]) {
    for row in st["repos"].as_array_mut().into_iter().flatten() {
        if let Some((_, sha)) = pushed.iter().find(|(n, _)| row["name"] == n.as_str()) {
            row["pushed"] = json!(sha);
        }
    }
}

/// True when the current `ready` hub stage `s` was reported under other extensions than the ones
/// that resolve now, or they no longer resolve (D6). The cheap checks run first.
fn ext_stale(root: &Path, st: &Value, s: &Stage) -> bool {
    let recorded = &st["stages"][s.id]["extensions"]["revision"];
    if current(st) != s.id
        || status_of(st, s.id) != READY
        || !recorded.is_string()
        || !hub_rules(root, st)
    {
        return false;
    }
    // ponytail: ext_stale runs resolve (up to 3 git subprocesses per frozen repo) on every
    // status/next/board poll of a ready hub stage; fine for a few repos, cache by (base, hub file
    // mtimes) if polls get slow.
    extension::resolve(s, &layers(root, st, s))
        .map_or(true, |r| r.revisions["revision"] != *recorded)
}

/// The badge brief (D6): `{stage, recorded, current: {revisions, preview}, changed, errors}` over
/// the stage's layers with the recorded bases and the current hub files.
pub fn stage_extensions(root: &Path, id: &str, stage_id: &str) -> Result<Value, String> {
    let s = stage(stage_id)?;
    let st = state_file::read(root, id)?;
    let ls = layers(root, &st, s);
    let recorded = st["stages"][s.id]
        .get("extensions")
        .cloned()
        .unwrap_or(Value::Null);
    let (revisions, preview, errors) =
        match (extension::resolve(s, &ls), extension::preview(s, &ls, None)) {
            (Ok(r), Ok(p)) => (r.revisions, json!(p), Vec::new()),
            (Err(e), _) | (_, Err(e)) => (Value::Null, Value::Null, e),
        };
    let changed = recorded["revision"].is_string() && recorded["revision"] != revisions["revision"];
    Ok(
        json!({"stage": s.id, "recorded": recorded, "current": {"revisions": revisions, "preview": preview},
              "changed": changed, "errors": errors}),
    )
}

/// The prefix of a hub `resolve` error (P2d D4).
pub const EXT_INVALID: &str = "extensions invalid:";

/// A `resolve` error: Mode 1 joins the errors with "\n" (one error = the 2.17.0 string); a hub
/// lists them under `EXT_INVALID`.
fn ext_error(hub: bool, errs: Vec<String>) -> String {
    if hub {
        format!("{EXT_INVALID}\n- {}", errs.join("\n- "))
    } else {
        errs.join("\n")
    }
}

/// A frozen row's `base`: missing or null = not recorded; any other non-string is kept as an
/// invalid value so it fails the 40-hex check instead of passing silently.
fn row_base(row: &Value) -> Option<String> {
    match row.get("base") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().unwrap_or_default().to_owned()),
    }
}

/// The extension layers of a stage (D4): Mode 1 the project root; a hub its root, plus from
/// Build on one repo layer per frozen row (in `st.repos` order) read at its recorded base.
fn layers(root: &Path, st: &Value, s: &Stage) -> Vec<Layer> {
    if !hub_rules(root, st) {
        return vec![Layer {
            label: "project",
            source: Source::Dir(root.to_path_buf()),
        }];
    }
    let mut out = vec![Layer {
        label: "hub",
        source: Source::Dir(root.to_path_buf()),
    }];
    if stages::index(s.id) >= stages::index("build") {
        // A frozen repo missing from repos.json is skipped; `worktree::frozen` fails Build on it.
        let all = repos::load_hub(root).unwrap_or_default();
        for row in st["repos"].as_array().into_iter().flatten() {
            let name = row["name"].as_str().unwrap_or_default();
            if let Some(r) = all.iter().find(|r| r.name == name) {
                out.push(Layer {
                    label: "repo",
                    source: Source::Git {
                        repo: name.to_owned(),
                        clone: crate::worktree::base(root, r),
                        base: row_base(row),
                    },
                });
            }
        }
    }
    out
}

/// The current stage's brief builds (extensions resolve); no telemetry. The runner calls it
/// before every spawn (P2d D9).
pub fn check_brief(root: &Path, id: &str) -> Result<(), String> {
    brief(root, &state_file::read(root, id)?).map(|_| ())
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
    // The stage agent keeps its configured model; the intent's model only drives the runner's
    // top-level session.
    let (model, source) = config::model_for(root, s.agent)?;
    let hub = hub_rules(root, st);
    let resolved = extension::resolve(s, &layers(root, st, s)).map_err(|e| ext_error(hub, e))?;
    let dir = intent_dir(root, &id);
    let parent = st["parent"].as_str().filter(|p| util::valid_id(p));
    let mut inputs: Vec<String> = s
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
    inputs.extend(resolved.inputs.iter().cloned());
    let output = util::rel(root, &dir.join(s.artifact));
    let recorded = &st["stages"][cur]["extensions"]["revision"];
    let ext_changed = hub
        && status == READY
        && recorded.is_string()
        && resolved.revisions["revision"] != *recorded;
    let stale: Vec<String> = STAGES
        .iter()
        .filter(|x| st["stages"][x.id]["stale"] == true || (ext_changed && x.id == cur))
        .map(|x| util::rel(root, &dir.join(x.artifact)))
        .collect();
    // Build ready on an accepted plan: pass 2 is due, not a review. Saying "ready for review"
    // here made every respawned session review and plan-accept the same plan again.
    let mut action = if crate::runner::build_pass2_due(st, cur) {
        format!(
            "The plan is accepted for revision {}: do not review it again. Run Build pass 2: the builder implements plan.md, then call report for {id} build.",
            st["stages"]["build"]["plan_accepted_revision"].as_str().unwrap_or_default()
        )
    } else if status == READY {
        format!("{output} is ready for review. A human runs: dtech-aidlc approve {id} {cur}   or   dtech-aidlc reject {id} {cur} --note \"...\"")
    } else {
        format!(
            "Run {} {id}: the {} subagent writes {output}, then call report for {id} {cur}.",
            s.command(),
            s.agent
        )
    };
    if !stale.is_empty() {
        action += &format!(
            " Stale, rewrite from the current inputs when the stage runs again: {}.",
            stale.join(", ")
        );
    }
    let mut out = json!({
        "id": id, "title": title, "stage": cur, "status": status,
        "agent": s.agent, "model": model, "model_source": source, "command": s.command(),
        "inputs": inputs, "output": output,
        "revision": if dir.join(s.artifact).is_file() { Some(if s.id == "build" { build_plan_revision(&dir.join("plan.md"))? } else { artifact_revision(&dir.join(s.artifact))? }) } else { None },
        "review_revision": if dir.join(s.artifact).is_file() { review_revision(root, &id, s, st).ok() } else { None },
        "headings": s.headings().into_iter().chain(resolved.added_headings.iter().map(String::as_str)).collect::<Vec<_>>(),
        "agent_extension": resolved.agent_extension,
        "note": st["stages"][cur]["note"], "stale": stale,
        "template": format!("{}{}", s.template.replace("{{title}}", title), resolved.fragment.as_deref().map(|x| format!("\n{x}")).unwrap_or_default()),
        "action": action,
    });
    if hub {
        // Every agent entry carries its text: from Build on the session cwd is the worktree,
        // where the hub-relative `agent_extension` path does not resolve.
        let mut ext = resolved.revisions.clone();
        ext["layers"] = resolved
            .entries
            .iter()
            .map(|e| e.to_json(e.kind == "agent"))
            .collect();
        out["extensions"] = ext;
        hub_brief(root, st, s, &mut out)?;
    }
    Ok(out)
}

/// Every intent in a hub (P2c fix 7), and any intent whose state already has `repos`, gets the
/// Affected repos rules. Mode 1 intents keep 2.15.0 behaviour. No state key is added at `start`.
fn hub_rules(root: &Path, st: &Value) -> bool {
    st.get("repos").is_some() || config::hub_mode(root).unwrap_or(false)
}

/// The task and the hub repos for a task intent's brief; at Design the Affected repos section.
fn hub_brief(root: &Path, st: &Value, s: &Stage, out: &mut Value) -> Result<(), String> {
    let t = st["task"]
        .as_str()
        .and_then(|t| task::load(root, t).ok())
        .unwrap_or(Value::Null);
    out["task"] = if st["task"].is_string() {
        json!({"id": st["task"], "title": t["title"], "description": t["description"], "repo_hints": t["repo_hints"]})
    } else {
        Value::Null
    };
    let id = id_of(st);
    if let Some(seen) = task_images(root, st, s) {
        out["task"]["images"] = seen.brief(root, st)?;
        out["task"]["image_support"] = json!(seen.sees.as_str());
        out["task"]["image_note"] = json!(seen.note(&out["task"]["images"]));
    }
    let from_build = stages::index(s.id) >= stages::index("build");
    let frozen = frozen_names(st);
    let rows: Vec<Value> = repos::load_hub(root)?
        .iter()
        .map(|r| {
            let base = crate::worktree::base(root, r);
            let mut row = json!({"name": r.name, "description": r.description, "github": r.github,
                "access": r.access.as_deref().unwrap_or("not-checked"),
                "clone": base.is_dir().then(|| base.to_string_lossy().into_owned())});
            if from_build && frozen.contains(&r.name.as_str()) {
                row["worktree"] = json!(root
                    .join(".dtech-aidlc/worktrees")
                    .join(&id)
                    .join(&r.name)
                    .to_string_lossy());
            }
            row
        })
        .collect();
    out["repos"] = Value::Array(rows);
    if takes_screenshots(s.id) {
        out["proof_dir"] = json!(proof::dir(root, &id, s.id).to_string_lossy());
    }
    if s.id == "design" {
        let template = out["template"].as_str().unwrap_or_default().to_owned();
        out["template"] = json!(format!("{template}\n{}", stages::HUB_SPEC_SECTION));
        if let Some(h) = out["headings"].as_array_mut() {
            h.push(json!(AFFECTED));
        }
    }
    Ok(())
}

/// The images of an intent's task, and whether the model that works on a stage sees them.
struct TaskImages {
    task: String,
    images: Vec<images::Image>,
    model: String,
    sees: Sees,
}

/// `None` when the task has no images.
fn task_images(root: &Path, st: &Value, s: &Stage) -> Option<TaskImages> {
    let task = st["task"].as_str()?;
    let images = images::of_task(root, task).ok()?;
    if images.is_empty() {
        return None;
    }
    let (model, sees) = stage_sight(root, st, s).unwrap_or(("unknown".into(), Sees::Unknown));
    Some(TaskImages {
        task: task.to_owned(),
        images,
        model,
        sees,
    })
}

/// The model of the stage agent, which opens the images, and whether it sees them.
fn stage_sight(root: &Path, st: &Value, s: &Stage) -> Result<(String, Sees), String> {
    let profile = crate::ai::load(root)?.active;
    let mut agent_model = config::model_for(root, s.agent)?.0;
    if agent_model == "inherit" {
        // The session's own model, as the runner picks it.
        let main = match s.id {
            "deploy" | "maintain" => s.agent,
            _ => "dtech-aidlc-loop-manager",
        };
        agent_model = model_for(root, st, main)?.0;
    }
    let (_, model, _) = crate::ai::resolve_model(&profile, &agent_model);
    let mark = ai_caps::image_mark(&profile, &model, &crate::ai::tests_of(root, &profile));
    Ok((ai_caps::shown(&model).to_owned(), mark.value))
}

impl TaskImages {
    /// `[{name, path}]`. The path is null for a model that sees no images, and for a session that
    /// is not recorded: its copies of the images could not be deleted with the task.
    fn brief(&self, root: &Path, st: &Value) -> Result<Value, String> {
        let readable = self.sees != Sees::No && self.is_recorded(root, &id_of(st))?;
        let rows = self.images.iter().map(|i| {
            let path = match readable {
                true => json!(i.path(root)?.to_string_lossy()),
                false => Value::Null,
            };
            Ok(json!({"name": i.name, "path": path}))
        });
        rows.collect::<Result<Vec<_>, String>>().map(Value::Array)
    }

    /// Whether the session that works now was recorded when it started. One that has just started
    /// is not `running` yet; Claude Code tells its commands the session's id.
    fn is_recorded(&self, root: &Path, id: &str) -> Result<bool, String> {
        let recorded = images::sessions(root, &self.task)?;
        let session = match runner::load(root, id)? {
            Some(run) if run.state == "running" => run.session,
            _ => std::env::var("CLAUDE_CODE_SESSION_ID").ok(),
        };
        Ok(recorded
            .iter()
            .any(|r| Some(&r.session) == session.as_ref()))
    }

    /// What the session is told.
    fn note(&self, brief: &Value) -> String {
        let model = &self.model;
        match self.sees {
            Sees::No => format!("{model} cannot see images, so the images of the task are not seen. Work from the text and say so in the artifact."),
            _ if brief[0]["path"].is_null() => "These images are not available in this session, because it did not start with them. Say so in the artifact. The next session of the hub gets them.".into(),
            Sees::Yes => "Give the paths to the stage agent, which opens each image with Read.".into(),
            Sees::Unknown => format!("It is not known whether {model} sees images. Give the paths to the stage agent, which opens each image with Read, and report it when they cannot be seen."),
        }
    }
}

const AFFECTED: &str = "Affected repos";

/// Names in the frozen `st.repos`.
fn frozen_names(st: &Value) -> Vec<&str> {
    st["repos"]
        .as_array()
        .map(|a| a.iter().filter_map(|r| r["name"].as_str()).collect())
        .unwrap_or_default()
}

/// Re-parses spec.md and writes the frozen repo set into `st` (not saved here).
fn freeze_repos(root: &Path, st: &mut Value, revision: &str) -> Result<(), String> {
    let id = id_of(st);
    let path = intent_dir(root, &id).join("spec.md");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read spec.md: {e}"))?;
    let mut rows = repos::affected(&text, &repos::load_hub(root)?)
        .map_err(|e| format!("spec.md: {AFFECTED}: {e}. {}", repos::REPOS_HINT))?;
    rows.sort_by(|a, b| (a.deploy_order, &a.name).cmp(&(b.deploy_order, &b.name)));
    let branch = format!("aidlc/{id}");
    let pushed: Vec<(String, String)> = st["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r["name"].as_str()?.into(), r["pushed"].as_str()?.into())))
        .collect();
    st["repos"] = rows
        .iter()
        .map(|a| json!({"name": a.name, "why": a.why, "deploy_order": a.deploy_order, "branch": branch}))
        .collect();
    set_pushed(st, &pushed);
    st["repos_revision"] = json!(revision);
    Ok(())
}

fn log_agent_review(st: &mut Value, action: &str, stage: &str, revision: &str, note: Option<&str>) {
    let mut event = json!({"at": util::now_iso(), "action": action, "stage": stage, "by": "delegated-agent-reviewer", "via": "agent-review", "origin": "workflow" , "revision": revision, "identity_authenticated": false, "independence_authenticated": false});
    if let Some(note) = note {
        event["note"] = json!(note);
    }
    if !st["history"].is_array() {
        st["history"] = json!([]);
    }
    st["history"].as_array_mut().expect("array").push(event);
}

fn artifact_revision(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read artifact: {e}"))?;
    Ok(util::fingerprint(&bytes))
}

/// Fingerprint tracked changes (including staged changes) and untracked file contents.
/// Fail closed if Git cannot describe the repository or reports an unresolved merge.
fn build_implementation_revision(root: &Path, id: &str, st: &Value) -> Result<String, String> {
    // Hub task intents with frozen repos: evidence comes from their worktrees, not the hub root.
    let frozen = crate::worktree::frozen(root, st)?;
    if !frozen.is_empty() {
        let mut evidence = crate::worktree::evidence(root, id, &frozen)?;
        evidence.extend_from_slice(
            artifact_revision(&intent_dir(root, id).join("plan.md"))?.as_bytes(),
        );
        return Ok(format!("build:{}", util::fingerprint(&evidence)));
    }
    let run_git = |args: &[&str]| -> Result<Vec<u8>, String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| format!("cannot inspect repository implementation changes: {e}"))?;
        if !out.status.success() {
            return Err("cannot establish Build implementation revision; a working Git repository is required".into());
        }
        Ok(out.stdout)
    };
    let status = run_git(&["status", "--porcelain=v1", "--untracked-files=all"])?;
    let status_text = String::from_utf8_lossy(&status);
    if status_text
        .lines()
        .any(|line| line.len() >= 2 && (line.as_bytes()[0] == b'U' || line.as_bytes()[1] == b'U'))
    {
        return Err("cannot review Build implementation with unresolved Git conflicts".into());
    }
    let diff = run_git(&[
        "diff",
        "HEAD",
        "--binary",
        "--",
        ".",
        ":(exclude).dtech-aidlc/**",
        ":(exclude)target/**",
    ])?;
    let untracked = run_git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    let intent_prefix = format!(".dtech-aidlc/intents/{id}/");
    let unmerged = run_git(&["ls-files", "-u", "-z"])?;
    if !unmerged.is_empty() {
        return Err("cannot review Build implementation with unresolved Git conflicts".into());
    }
    let changed_paths = run_git(&[
        "diff",
        "HEAD",
        "--name-only",
        "-z",
        "--",
        ".",
        ":(exclude).dtech-aidlc/**",
        ":(exclude)target/**",
    ])?;
    if changed_paths
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .any(|p| String::from_utf8_lossy(p).starts_with(&intent_prefix))
    {
        return Err(
            "Build changes include an intent artifact; cannot isolate implementation revision"
                .into(),
        );
    }
    let mut evidence = diff;
    for path in untracked.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path_text = String::from_utf8(path.to_vec())
            .map_err(|_| "untracked path is not valid UTF-8".to_owned())?;
        if path_text.starts_with(".dtech-aidlc/") || path_text.starts_with("target/") {
            continue;
        }
        let bytes = std::fs::read(root.join(&path_text))
            .map_err(|e| format!("cannot read untracked implementation file {path_text}: {e}"))?;
        evidence.extend_from_slice(&(path.len() as u64).to_le_bytes());
        evidence.extend_from_slice(path);
        evidence.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        evidence.extend_from_slice(&bytes);
    }
    let plan = artifact_revision(&intent_dir(root, id).join("plan.md"))?;
    evidence.extend_from_slice(plan.as_bytes());
    Ok(format!("build:{}", util::fingerprint(&evidence)))
}

fn build_plan_revision(path: &Path) -> Result<String, String> {
    Ok(format!("plan:{}", artifact_revision(path)?))
}

fn build_revision(root: &Path, id: &str, st: &Value) -> Result<String, String> {
    let implementation = build_implementation_revision(root, id, st)?;
    let plan = build_plan_revision(&intent_dir(root, id).join("plan.md"))?;
    Ok(format!("{}:{}", implementation, plan))
}

fn review_revision(root: &Path, id: &str, stage: &Stage, state: &Value) -> Result<String, String> {
    if stage.id == "build" && state["stages"]["build"]["plan_accepted_revision"].is_string() {
        build_revision(root, id, state)
    } else if stage.id == "build" {
        build_plan_revision(&intent_dir(root, id).join("plan.md"))
    } else {
        artifact_revision(&intent_dir(root, id).join(stage.artifact))
    }
}

/// Checks that `text` holds every heading of the stage, with those its extensions add, and for a
/// hub's spec the Affected repos table. Returns the revisions of the extensions (hub only).
pub(crate) fn check_text(
    root: &Path,
    st: &Value,
    s: &Stage,
    text: &str,
) -> Result<Option<Value>, String> {
    let rel = util::rel(root, &intent_dir(root, &id_of(st)).join(s.artifact));
    let hub = hub_rules(root, st);
    // Mode 1 keeps 2.17.0's template-only check (the agent file is not read).
    let (extra, revisions) = if hub {
        let r = extension::resolve(s, &layers(root, st, s)).map_err(|e| ext_error(true, e))?;
        (r.added_headings, Some(r.revisions))
    } else {
        (
            extension::template_fragment(
                s,
                &Layer {
                    label: "project",
                    source: Source::Dir(root.to_path_buf()),
                },
            )?
            .1,
            None,
        )
    };
    let hub_design = s.id == "design" && hub;
    let required: Vec<&str> = s
        .headings()
        .into_iter()
        .chain(extra.iter().map(String::as_str))
        .chain(hub_design.then_some(AFFECTED))
        .collect();
    let problems = artifact::check(text, &required);
    if !problems.is_empty() {
        let affected = format!("## {AFFECTED}");
        let hint = if hub_design && problems.iter().any(|p| p.contains(&affected)) {
            format!("\n{}", repos::REPOS_HINT)
        } else {
            String::new()
        };
        return Err(format!(
            "{rel} is incomplete:\n- {}{hint}",
            problems.join("\n- ")
        ));
    }
    if hub_design {
        repos::affected(text, &repos::load_hub(root)?)
            .map_err(|e| format!("spec.md: {AFFECTED}: {e}. {}", repos::REPOS_HINT))?;
    }
    Ok(revisions)
}

/// Check the current stage's artifact and mark it ready for review.
pub fn report(root: &Path, via: &str, id: Option<&str>, stage_id: &str) -> Result<Value, String> {
    traced(root, via, "stage.reported", id, Some(stage_id), || {
        let id = resolve(root, id)?;
        let st = state_file::read(root, &id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        let path = intent_dir(root, &id).join(s.artifact);
        let rel = util::rel(root, &path);
        let text = std::fs::read_to_string(&path)
            .map_err(|_| format!("{rel} does not exist; write it first"))?;
        let checked = util::fingerprint(text.as_bytes());
        check_text(root, &st, s, &text)?;
        // Before any revision is computed: the evidence of a file changes when it is committed.
        // The repos' hooks can take minutes, so this runs once and never inside the change.
        let committed = commits_work(s).then(|| changes::commit_stage(root, &st, s.id));
        let heads = (s.id == "deploy").then(|| changes::remote_heads(root, &st));
        let commit_error = committed.and_then(Result::err);

        let (outcome, _) = state_file::change(root, &id, |st| {
            // A person may have closed the intent or gone back meanwhile.
            let cur = current(st);
            if cur != s.id && !commits_work(s) {
                return Err(format!("{id} is at stage {cur}, not {}", s.id));
            }
            if cur != s.id {
                let e = commit_error.as_deref().map(masked);
                return Err(format!(
                    "{id} changed while the report committed its work: it is at stage {cur} now, not {}. The report changed nothing{}",
                    s.id,
                    e.map(|e| format!("; the commit failed too: {e}")).unwrap_or_default()
                ));
            }
            if let Some(e) = &commit_error {
                return Ok(Change::save(Err(commit_failed(st, via, s, e))));
            }
            if file_hash(&path).as_ref() != Some(&checked) {
                return Err("The file changed. Report again.".into());
            }
            if let Some(heads) = &heads {
                set_pushed(st, heads);
            }
            let extensions = check_text(root, st, s, &text)?;
            let revision = mark_ready(root, &id, st, s, extensions)?;
            log(st, via, "report", s.id, None);
            Ok(Change::save(Ok(revision)).while_same(path.clone(), Some(checked.clone())))
        })?;
        let revision = outcome?;
        Ok(json!({
            "id": id, "stage": s.id, "status": READY, "artifact": rel,
            "revision": revision,
            "action": format!("A reviewer checks {rel} at this revision; use agent-review evidence for loop decisions, or the existing human CLI gate."),
        }))
    })
}

/// Makes the stage `ready` at the version its file has now; the new `revision`.
fn mark_ready(
    root: &Path,
    id: &str,
    st: &mut Value,
    s: &Stage,
    extensions: Option<Value>,
) -> Result<String, String> {
    let path = intent_dir(root, id).join(s.artifact);
    st["stages"][s.id]["status"] = json!(READY);
    if let Some(r) = extensions {
        st["stages"][s.id]["extensions"] = r;
    }
    let artifact_revision = artifact_revision(&path)?;
    st["stages"][s.id]["artifact_revision"] = json!(artifact_revision);
    let revision = if s.id == "build" {
        build_plan_revision(&path)?
    } else {
        artifact_revision
    };
    st["stages"][s.id]["revision"] = json!(revision);
    // A plan edited after acceptance needs plan-accept again before implementation review.
    if s.id == "build" && st["stages"][s.id]["plan_accepted_revision"] == json!(revision) {
        st["stages"][s.id]["review_revision"] = json!(build_revision(root, id, st)?);
    } else {
        if s.id == "build" {
            st["stages"][s.id]["plan_accepted_revision"] = Value::Null;
        }
        st["stages"][s.id]["review_revision"] = json!(review_revision(root, id, s, st)?);
    }
    if let Some(e) = st["stages"][s.id].as_object_mut() {
        e.remove("stale");
        e.remove("edited");
    }
    Ok(revision)
}

/// Makes the stage `ready` at the version a person wrote. It is not a [`reset_from`]: the stage
/// gets no `stale` and no note, so it goes to its gate and is not written again.
pub(crate) fn set_edited(
    st: &mut Value,
    s: &Stage,
    artifact_revision: &str,
    extensions: Option<Value>,
    by: &str,
) {
    let revision = if s.id == "build" {
        format!("plan:{artifact_revision}")
    } else {
        artifact_revision.to_owned()
    };
    let mut row = json!({
        "status": READY, "artifact_revision": artifact_revision, "revision": revision,
        "review_revision": revision, "edited": {"by": by, "at": util::now_iso()},
    });
    if let Some(p) = st["stages"][s.id].get("policy") {
        row["policy"] = p.clone();
    }
    if let Some(x) = extensions {
        row["extensions"] = x;
    }
    if s.id == "build" {
        row["plan_accepted_revision"] = Value::Null;
    }
    st["stages"][s.id] = row;
}

/// The stages that change the worktrees, so their report commits.
fn commits_work(s: &Stage) -> bool {
    matches!(s.id, "build" | "test" | "deploy")
}

/// `text` without the tokens of this process's environment.
fn masked(text: &str) -> String {
    let secrets = github::secrets(&std::env::vars().collect::<Vec<_>>());
    util::mask_secrets(text, &secrets)
}

/// Records why a report could not commit; the masked reason, for the caller to return. The stage
/// is not ready then, also when an earlier report had made it so. (Build that is `ready` on its
/// accepted plan alone stays so: the runner does not count that as ready.)
fn commit_failed(st: &mut Value, via: &str, s: &Stage, error: &str) -> String {
    let reason = masked(error);
    if status_of(st, s.id) == READY && !runner::build_pass2_due(st, s.id) {
        st["stages"][s.id]["status"] = json!(PENDING);
    }
    log(st, via, runner::COMMIT_FAILED, s.id, Some(&reason));
    reason
}

/// Refuses to approve a stage whose worktrees changed after its report. It commits nothing and
/// runs no hook: the reviewer would otherwise accept something else than what they read.
fn refuse_changed(root: &Path, st: &Value, s: &Stage) -> Result<(), GateError> {
    if !commits_work(s) {
        return Ok(());
    }
    let dirty = changes::dirty(root, st).map_err(|m| refuse(500, "gate_failed", m))?;
    if dirty.is_empty() {
        return Ok(());
    }
    let keep = if s.id == "build" {
        ""
    } else {
        ", or use Commit and push in Work in progress when you looked at the changes and want to keep them"
    };
    Err(refuse(
        409,
        "changed_after_report",
        format!(
            "files changed after the report: {}. Report {} again to commit them and give the reviewer a new revision, reject it or go back{keep}",
            dirty.join("; "),
            s.id
        ),
    ))
}

/// Refuses to approve Deploy without a reason while commits may exist only on this machine.
fn refuse_unpushed(root: &Path, st: &Value) -> Result<(), GateError> {
    let left: Vec<String> = changes::summary(root, st)
        .iter()
        .filter(|r| r.may_be_unpushed())
        .map(|r| match r.unpushed {
            Some(n) => format!("{} ({n} not pushed)", r.name),
            None => format!("{} (git could not tell)", r.name),
        })
        .collect();
    if left.is_empty() {
        return Ok(());
    }
    Err(refuse(
        409,
        "not_pushed",
        format!(
            "commits are not pushed: {}. Push them, or approve with a note that says why",
            left.join(", ")
        ),
    ))
}

/// Why a gate decision was refused: an HTTP status, a stable code and the human message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl From<GateError> for String {
    fn from(e: GateError) -> String {
        e.message
    }
}

fn refuse(status: u16, code: &'static str, message: impl Into<String>) -> GateError {
    GateError {
        status,
        code,
        message: message.into(),
    }
}

/// The one human gate: `approve`, `reject`, `decide` and the board all call it (spec D1).
/// `revision` binds the decision to the reviewed artifact; `None` keeps the 2.14.0 checks.
pub fn gate(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    decision: &str,
    revision: Option<&str>,
    reason: Option<&str>,
) -> Result<Value, GateError> {
    let event = if decision == "reject" {
        "gate.rejected"
    } else {
        "gate.approved"
    };
    let mut refused = None;
    traced(root, via, event, Some(id), Some(stage_id), || {
        gate_inner(root, via, id, stage_id, decision, revision, reason).map_err(|e| {
            let m = e.message.clone();
            refused = Some(e);
            m
        })
    })
    .map_err(|m| {
        refused
            .take()
            .unwrap_or_else(|| refuse(500, "gate_failed", m))
    })
}

fn gate_inner(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    decision: &str,
    revision: Option<&str>,
    reason: Option<&str>,
) -> Result<Value, GateError> {
    let approving = match decision {
        "approve" => true,
        "reject" => false,
        _ => {
            return Err(refuse(
                400,
                "bad_decision",
                format!("unknown decision {decision}; decisions: approve, reject"),
            ))
        }
    };
    let s = stage(stage_id).map_err(|m| refuse(400, "unknown_stage", m))?;
    // A reject's note is trimmed (2.14.0); an approve's note is kept as given.
    let note = if approving {
        reason
    } else {
        reason.map(str::trim)
    };
    if !approving && note.unwrap_or("").is_empty() {
        return Err(refuse(
            400,
            "reason_required",
            "reject needs a note that says what to change",
        ));
    }
    if note.is_some_and(|n| n.trim().chars().count() > 2000) {
        return Err(refuse(
            400,
            "reason_too_long",
            "the reason is longer than 2000 characters",
        ));
    }
    // The version of the first read is the one decided on, also when the caller named none.
    let mut fixed = None;
    let ((rev, reset, plan_accepted), st) = state_file::change(root, id, |st| {
        let cur = current(st);
        if cur == CLOSED {
            let m = if approving {
                format!("{id} is at stage closed, not {}", s.id)
            } else {
                format!("{id} is closed")
            };
            return Err(refuse(409, "intent_closed", m));
        }
        // Read before the checks, compared again under the lock.
        let file = intent_dir(root, id).join(s.artifact);
        let hash = file_hash(&file);
        let status = status_of(st, s.id).to_owned();
        let not_current = || format!("{id} is at stage {cur}, not {}", s.id);
        let not_ready = || format!("{} is {status}; its artifact must be reported first", s.id);
        let expected = row_revision(st, s).as_str().map(str::to_owned);
        if *fixed.get_or_insert_with(|| (expected.clone(), hash.clone()))
            != (expected.clone(), hash.clone())
        {
            return Err(stale_revision());
        }
        let edited =
            approving && cur == s.id && status == READY && st["stages"][s.id]["edited"].is_object();
        // An edited plan: approving it would approve a Build that did not run.
        let edited_plan = edited
            && s.id == "build"
            && expected.as_deref().is_some_and(|r| r.starts_with("plan:"));
        if edited_plan {
            if st["stages"]["build"]["plan_accepted_revision"].is_string() {
                return Err(refuse(
                    409,
                    "plan_accepted",
                    "the plan is accepted already; the next session implements it",
                ));
            }
            let rev = revision
                .or(expected.as_deref())
                .unwrap_or_default()
                .to_owned();
            check_bound(root, id, st, s, &rev)?;
            check_policy(root, via, id, st, s)?;
            // Before `refuse_changed`: a returned Build can have uncommitted files, and accepting
            // a plan approves no code.
            st["stages"]["build"]["plan_accepted_revision"] = json!(rev);
            log(st, via, "plan-accept", s.id, note);
            log_decision(st, decision, Some(&rev), note, via);
            return Ok(Change::save((Some(rev), Vec::new(), true)).while_same(file, hash));
        }
        if approving && cur == s.id && status == READY {
            refuse_changed(root, st, s)?;
        }
        if let Some(r) = revision {
            check_bound(root, id, st, s, r)?;
        }
        check_policy(root, via, id, st, s)?;
        let idx = stages::index(s.id).expect("known stage");
        if revision.is_none() {
            if approving && cur != s.id {
                return Err(refuse(409, "gate_refused", not_current()));
            }
            if approving && status != READY {
                return Err(refuse(409, "gate_refused", not_ready()));
            }
            if !approving && idx > position(st) {
                return Err(refuse(
                    409,
                    "gate_refused",
                    format!("{} is not reached yet; {id} is at stage {cur}", s.id),
                ));
            }
            if !approving && status == PENDING {
                return Err(refuse(
                    409,
                    "gate_refused",
                    format!("{} has nothing to reject yet", s.id),
                ));
            }
            // A commit made after the Build report changes its revision, also for a caller that
            // names none. So does a crash while an edited file was saved.
            if approving && (edited || (s.id == "build" && !frozen_names(st).is_empty())) {
                if let Some(r) = expected.as_deref() {
                    check_bound(root, id, st, s, r)?;
                }
            }
        }
        if approving && s.id == "deploy" && note.unwrap_or("").trim().is_empty() {
            refuse_unpushed(root, st)?;
        }
        let rev = revision.map(str::to_owned).or(expected);
        let origin = decision_origin(via);
        let mut reset = Vec::new();
        if approving && s.id == "design" && hub_rules(root, st) {
            freeze_repos(root, st, rev.as_deref().unwrap_or_default())
                .map_err(|m| refuse(409, "affected_repos_invalid", m))?;
        }
        if approving {
            let mut entry = json!({"status": APPROVED, "by": util::who(), "origin": origin, "at": util::now_iso()});
            if let Some(n) = note {
                entry["note"] = json!(n);
            }
            entry["revision"] = json!(rev);
            for k in ["policy", "extensions"] {
                if let Some(v) = st["stages"][s.id].get(k) {
                    entry[k] = v.clone();
                }
            }
            st["stages"][s.id] = entry;
        } else {
            reset = reset_from(
                root,
                st,
                &intent_dir(root, id),
                idx,
                "rejected",
                note.unwrap_or(""),
            );
        }
        log(st, via, decision, s.id, note);
        log_decision(st, decision, rev.as_deref(), note, via);
        Ok(Change::save((rev, reset, false)).while_same(file, hash))
    })?;
    if plan_accepted {
        return Ok(
            json!({"id": id, "stage": s.id, "status": READY, "action": "Plan accepted. The next session implements it.", "revision": rev}),
        );
    }
    if approving {
        let next = brief(root, &st).map_err(|m| refuse(500, "gate_failed", m))?;
        Ok(
            json!({"id": id, "stage": s.id, "status": APPROVED, "next": next["stage"], "action": next["action"], "revision": rev}),
        )
    } else {
        Ok(json!({
            "id": id, "stage": s.id, "status": PENDING, "reset": reset,
            "action": format!("Rerun {} {id}; the agent reads the note and revises {}.", s.command(), s.artifact),
            "revision": rev,
        }))
    }
}

fn decision_origin(via: &str) -> &'static str {
    if via == "board" {
        "app"
    } else {
        util::origin()
    }
}

/// Adds what a gate decision binds to, to the history entry just logged.
fn log_decision(
    st: &mut Value,
    decision: &str,
    revision: Option<&str>,
    note: Option<&str>,
    via: &str,
) {
    if let Some(h) = st["history"].as_array_mut().and_then(|a| a.last_mut()) {
        h["decision"] = json!(decision);
        h["actor"] = json!("local");
        h["revision"] = json!(revision);
        h["reason"] = json!(note);
        h["origin"] = json!(decision_origin(via));
    }
}

fn stale_revision() -> GateError {
    refuse(
        409,
        "stale_revision",
        "the artifact changed since this revision; reload and review the current revision",
    )
}

/// The decision is bound to revision `r` of the open, ready stage `s`: refused when `s` is not the
/// open stage, not ready, or its artifact (or extensions) changed since `r`.
fn check_bound(root: &Path, id: &str, st: &Value, s: &Stage, r: &str) -> Result<(), GateError> {
    let cur = current(st);
    let status = status_of(st, s.id);
    if cur != s.id {
        return Err(refuse(
            409,
            "not_current_stage",
            format!("{id} is at stage {cur}, not {}", s.id),
        ));
    }
    if status != READY {
        return Err(refuse(
            409,
            "not_ready",
            format!("{} is {status}; its artifact must be reported first", s.id),
        ));
    }
    let expected = row_revision(st, s).as_str();
    let actual = review_revision(root, id, s, st).map_err(|m| refuse(500, "gate_failed", m))?;
    if expected != Some(r) || actual != r || ext_stale(root, st, s) {
        return Err(stale_revision());
    }
    Ok(())
}

/// A delegated stage is the loop's to decide, unless the runner handed it to a person because the
/// loop's review made no decision (`awaiting_approval`). Only the board is refused.
fn check_policy(root: &Path, via: &str, id: &str, st: &Value, s: &Stage) -> Result<(), GateError> {
    let escalated = || {
        crate::runner::load(root, id)
            .ok()
            .flatten()
            .is_some_and(|r| {
                r.state == "awaiting_approval"
                    && r.reason.as_deref() == Some(crate::runner::NO_DECISION)
            })
    };
    if matches!(via, "board" | "assistant")
        && effective_policy(root, st, s.id)
            .map_err(|m| refuse(500, "gate_failed", m))?
            .as_deref()
            == Some("delegated")
        && !escalated()
    {
        return Err(refuse(
            409,
            "policy_delegated",
            format!(
                "stage {} is delegated to the loop's agent review; the board cannot decide it",
                s.id
            ),
        ));
    }
    Ok(())
}

/// The board's "go back": from the open, ready stage `stage_id` (bound to `revision` like
/// [`gate`]) back to the earlier stage `to`, with a required note. The same reset as `back`;
/// the history entry also carries the gate's stage and revision.
pub fn gate_back(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    revision: &str,
    to: &str,
    reason: &str,
) -> Result<Value, GateError> {
    let note = reason.trim();
    if note.is_empty() {
        return Err(refuse(
            400,
            "reason_required",
            "going back needs a note that says what to change",
        ));
    }
    if note.chars().count() > 2000 {
        return Err(refuse(
            400,
            "reason_too_long",
            "the reason is longer than 2000 characters",
        ));
    }
    let s = stage(stage_id).map_err(|m| refuse(400, "unknown_stage", m))?;
    let target = stage(to).map_err(|m| refuse(400, "unknown_stage", m))?;
    if stages::index(target.id) >= stages::index(s.id) {
        return Err(refuse(
            400,
            "bad_back_stage",
            format!("{} is not before {}; use reject", target.id, s.id),
        ));
    }
    let extra = json!({"from": s.id, "revision": revision, "origin": if via == "board" { "app" } else { util::origin() }});
    let file = intent_dir(root, id).join(s.artifact);
    let mut bound = false;
    let moved = back_change(root, via, id, target.id, note, Some(&extra), |st| {
        bound = false;
        let hash = file_hash(&file);
        if current(st) == CLOSED {
            return Err(refuse(409, "intent_closed", format!("{id} is closed")));
        }
        check_bound(root, id, st, s, revision)?;
        check_policy(root, via, id, st, s)?;
        bound = true;
        Ok(Some((file.clone(), hash)))
    });
    // A decision that was refused before the step back is no "back" in the telemetry.
    match moved {
        Err(e) if !bound => Err(e),
        moved => {
            let mut refused = None;
            let r = moved.map_err(|e| {
                let m = e.message.clone();
                refused = Some(e);
                m
            });
            traced(root, via, "gate.back", Some(id), Some(target.id), || r)
                .map_err(|m| refused.unwrap_or_else(|| refuse(409, "gate_refused", m)))
        }
    }
}

/// Human gate: accept the current stage's reported artifact.
pub fn approve(root: &Path, id: &str, stage_id: &str, note: Option<&str>) -> Result<Value, String> {
    gate(root, "cli", id, stage_id, "approve", None, note).map_err(String::from)
}

/// Human gate: send a stage back with a note. Every later stage returns to pending too;
/// artifacts stay on disk for the agent to revise.
pub fn reject(root: &Path, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    gate(root, "cli", id, stage_id, "reject", None, Some(note)).map_err(String::from)
}

/// Human gate: go back to an earlier stage than the open one. Same reset as `reject`.
pub fn back(root: &Path, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    back_via(root, "cli", id, stage_id, note)
}

pub(crate) fn back_via(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    note: &str,
) -> Result<Value, String> {
    traced(root, via, "gate.back", Some(id), Some(stage_id), || {
        Ok(back_change(root, via, id, stage_id, note, None, |_| {
            Ok(None)
        })?)
    })
}

/// A stage file and the hash it must still have when the state is saved.
type SameFile = Option<(PathBuf, Option<String>)>;

/// The one change behind `back` and [`gate_back`]: `check` sees the same state that is reset, and
/// `extra` fields are merged into the history entry.
fn back_change(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    note: &str,
    extra: Option<&Value>,
    mut check: impl FnMut(&Value) -> Result<SameFile, GateError>,
) -> Result<Value, GateError> {
    let refused = |m: String| refuse(409, "gate_refused", m);
    let note = note.trim();
    if note.is_empty() {
        return Err(refused("back needs a note that says what to change".into()));
    }
    let ((s, reset), _) = state_file::change(root, id, |st| {
        let same = check(st)?;
        if current(st) == CLOSED {
            return Err(refused(format!("{id} is closed")));
        }
        let s = stage(stage_id).map_err(refused)?;
        let idx = stages::index(s.id).expect("known stage");
        if idx > position(st) {
            return Err(refused(format!(
                "{} is not reached yet; {id} is at stage {}",
                s.id,
                current(st)
            )));
        }
        if idx == position(st) {
            return Err(refused(format!(
                "{} is the open stage or not reached; use reject",
                s.id
            )));
        }
        let reset = reset_from(root, st, &intent_dir(root, id), idx, "back", note);
        log(st, via, "back", s.id, Some(note));
        if let (Some(Value::Object(x)), Some(h)) = (
            extra,
            st["history"].as_array_mut().and_then(|a| a.last_mut()),
        ) {
            for (k, v) in x {
                h[k] = v.clone();
            }
        }
        let change = Change::save((s, reset));
        Ok(match same {
            Some((file, hash)) => change.while_same(file, hash),
            None => change,
        })
    })?;
    Ok(json!({
        "id": id, "stage": s.id, "status": PENDING, "reset": reset,
        "action": format!("Rerun {} {id}; the agent reads the note and revises {}.", s.command(), s.artifact),
    }))
}

/// The shared reset for `reject` and `back`: the stage gets a note, every later stage goes
/// to pending, and a later stage whose artifact is on disk is marked stale. Returns the later
/// stages that were not pending.
fn reset_from(
    root: &Path,
    st: &mut Value,
    dir: &Path,
    idx: usize,
    prefix: &str,
    note: &str,
) -> Vec<&'static str> {
    st["stages"][STAGES[idx].id] = json!({"status": PENDING, "note": format!("{prefix}: {note}")});
    if hub_rules(root, st) && dir.join(STAGES[idx].artifact).is_file() {
        st["stages"][STAGES[idx].id]["stale"] = json!(true);
    }
    reset_later(st, dir, &STAGES[idx])
}

/// Sends every stage after `s` to pending; one whose artifact is on disk is marked stale. Returns
/// those that were not pending.
pub(crate) fn reset_later(st: &mut Value, dir: &Path, s: &Stage) -> Vec<&'static str> {
    let after = stages::index(s.id).map_or(STAGES.len(), |i| i + 1);
    let mut reset = Vec::new();
    for later in &STAGES[after..] {
        if status_of(st, later.id) != PENDING {
            reset.push(later.id);
        }
        st["stages"][later.id] = if dir.join(later.artifact).is_file() {
            json!({"status": PENDING, "stale": true})
        } else {
            json!({"status": PENDING})
        };
    }
    reset
}

/// Human gate: skip the current stage, with a reason.
pub fn skip(root: &Path, id: &str, stage_id: &str, reason: &str) -> Result<Value, String> {
    skip_via(root, "cli", id, stage_id, reason)
}

fn skip_via(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    reason: &str,
) -> Result<Value, String> {
    traced(root, via, "stage.skipped", Some(id), Some(stage_id), || {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("skip needs a reason".into());
        }
        let (s, st) = state_file::change::<_, String>(root, id, |st| {
            let s = stage(stage_id)?;
            let cur = current(st);
            if cur != s.id {
                return Err(format!("{id} is at stage {cur}, not {}", s.id));
            }
            st["stages"][s.id] = json!({"status": SKIPPED, "reason": reason, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
            log(st, via, "skip", s.id, Some(reason));
            Ok(Change::save(s))
        })?;
        let next = brief(root, &st)?;
        Ok(
            json!({"id": id, "stage": s.id, "status": SKIPPED, "next": next["stage"], "action": next["action"]}),
        )
    })
}

/// Human gate: close the intent at any stage, with a reason. Stage statuses and artifacts
/// stay as they are; a closed intent takes no more gates.
pub fn close(root: &Path, id: &str, reason: &str) -> Result<Value, String> {
    close_via(root, "cli", id, reason)
}

pub(crate) fn close_via(root: &Path, via: &str, id: &str, reason: &str) -> Result<Value, String> {
    traced(root, via, "intent.closed", Some(id), None, || {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("close needs a reason".into());
        }
        let ((cur, unpushed), st) = state_file::change::<_, String>(root, id, |st| {
            let cur = current(st);
            if cur == CLOSED {
                return Err(format!("{id} is already closed"));
            }
            st["closed"] = json!({"reason": reason, "at_stage": cur, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
            // Never a reason to refuse: abandoning work is a valid choice, but it stays visible. A
            // repo git cannot read counts once its worktree had been made.
            let unpushed: Vec<String> = changes::summary(root, st)
                .into_iter()
                .filter(changes::Summary::leaves_work)
                .map(|r| r.name)
                .collect();
            if !unpushed.is_empty() {
                st["closed"]["unpushed"] = json!(unpushed);
            }
            log(st, via, "close", cur, Some(reason));
            Ok(Change::save((cur, unpushed)))
        })?;
        let next = brief(root, &st)?;
        let mut out = json!({"id": id, "stage": CLOSED, "at_stage": cur, "action": next["action"]});
        if !unpushed.is_empty() {
            out["unpushed"] = json!(unpushed);
        }
        Ok(out)
    })
}

const DECIDE_ACTIONS: &str = "approve, reject, back, skip, close, plan-accept";

/// Record a loop-only delegated reviewer decision against the exact reported artifact bytes.
/// `agent-review` is a workflow attribution, not authenticated identity or independence.
pub fn agent_review(
    root: &Path,
    id: &str,
    stage_id: &str,
    decision: &str,
    revision: &str,
    note: Option<&str>,
) -> Result<Value, String> {
    if !matches!(stage_id, "plan" | "design" | "build" | "test") {
        return Err("agent review is available only for Plan, Design, Build, and Test".into());
    }
    if !matches!(decision, "approve" | "reject" | "plan-accept") {
        return Err("review decision must be approve, reject, or plan-accept".into());
    }
    let s = stage(stage_id)?;
    traced(
        root,
        "agent-review",
        "gate.reviewed",
        Some(id),
        Some(stage_id),
        || {
            let file = intent_dir(root, id).join(s.artifact);
            state_file::change::<_, String>(root, id, |st| {
            let hash = file_hash(&file);
            let done = |v: Value| Change::save(v).while_same(file.clone(), hash.clone());
            if current(st) != s.id {
                return Err(format!(
                    "{} must be the current stage before agent review",
                    s.id
                ));
            }
            if decision != "plan-accept"
                && effective_policy(root, st, s.id)?.as_deref() == Some("human")
            {
                return Err(format!("stage {} needs a human decision (gate policy human); approve or reject it on the board or with dtech-aidlc approve|reject", s.id));
            }
            if decision == "plan-accept" {
                if stage_id != "build" {
                    return Err("plan-accept is only valid for the Build plan".into());
                }
                let actual = build_plan_revision(&intent_dir(root, id).join("plan.md"))?;
                if revision.is_empty() || revision != actual {
                    return Err(
                        "plan review evidence is missing or stale for the current plan.md revision"
                            .into(),
                    );
                }
                if st["stages"]["build"]["revision"] != actual {
                    return Err(
                        "Build plan revision was not reported or changed after report".into(),
                    );
                }
                log_agent_review(st, "plan-accept", "build", &actual, None);
                st["stages"]["build"]["plan_accepted_revision"] = json!(actual);
                                return Ok(done(json!({"id": id, "stage": "build", "status": status_of(st, "build"), "revision": actual, "action": "Plan accepted for this revision. Run Build pass 2."})));
            }
            if status_of(st, s.id) != READY {
                return Err(format!(
                    "{} must be the current ready stage before agent review",
                    s.id
                ));
            }
            if decision == "approve" {
                refuse_changed(root, st, s)?;
            }
            let actual = review_revision(root, id, s, st)?;
            let expected = if s.id == "build" {
                &st["stages"][s.id]["review_revision"]
            } else {
                &st["stages"][s.id]["revision"]
            };
            if revision.is_empty() || revision != actual || expected != revision {
                return Err(
                    "review evidence is missing or stale for the current artifact revision".into(),
                );
            }
            if decision == "approve" && ext_stale(root, st, s) {
                return Err("review evidence is stale: extensions changed since report".into());
            }
            let note = note.unwrap_or("").trim();
            if decision == "reject" && note.is_empty() {
                return Err("a rejected review needs a note".into());
            }
            if decision == "approve"
                && s.id == "build"
                && st["stages"]["build"]["plan_accepted_revision"]
                    != json!(build_plan_revision(&intent_dir(root, id).join("plan.md"))?)
            {
                return Err("Build is not complete: accept the current plan.md revision with plan-accept, implement it, and report before approval".into());
            }
            if decision == "approve" {
                if s.id == "design" && hub_rules(root, st) {
                    freeze_repos(root, st, &actual)?;
                }
                let policy = st["stages"][s.id].get("policy").cloned();
                let extensions = st["stages"][s.id].get("extensions").cloned();
                st["stages"][s.id] = json!({
                    "status": APPROVED, "by": "delegated-agent-reviewer", "via": "agent-review",
                    "revision": actual, "note": note, "at": util::now_iso(),
                    "identity_authenticated": false, "independence_authenticated": false
                });
                if let Some(p) = policy {
                    st["stages"][s.id]["policy"] = p;
                }
                if let Some(x) = extensions {
                    st["stages"][s.id]["extensions"] = x;
                }
                log_agent_review(st, "approve", s.id, &actual, Some(note));
                let next = brief(root, st)?;
                                Ok(done(json!({"id": id, "stage": s.id, "status": APPROVED, "revision": actual, "next": next["stage"], "action": next["action"]})))
            } else {
                st["stages"][s.id] = json!({"status": PENDING, "note": format!("rejected: {note}"), "review_revision": actual});
                let reset = reset_later(st, &intent_dir(root, id), s);
                log_agent_review(st, "reject", s.id, &actual, Some(note));
                                Ok(done(json!({"id": id, "stage": s.id, "status": PENDING, "reset": reset, "revision": actual, "action": format!("Rerun {} {id}; the agent reads the review note and revises {}.", s.command(), s.artifact)})))
            }
            })
            .map(|(v, _)| v)
        },
    )
}

/// The one gate entry Claude may run, after the user answered a question. Same gates as the
/// typed verbs, recorded with `via: ask`. For `skip` and `close` the note is the reason.
pub fn decide(
    root: &Path,
    id: &str,
    action: &str,
    stage_id: Option<&str>,
    note: Option<&str>,
) -> Result<Value, String> {
    let need_stage = || stage_id.ok_or(format!("{action} needs a stage"));
    let text = note.unwrap_or("");
    match action {
        "approve" => {
            gate(root, "ask", id, need_stage()?, "approve", None, note).map_err(String::from)
        }
        "reject" => {
            gate(root, "ask", id, need_stage()?, "reject", None, Some(text)).map_err(String::from)
        }
        "back" => back_via(root, "ask", id, need_stage()?, text),
        "skip" => skip_via(root, "ask", id, need_stage()?, text),
        "close" => close_via(root, "ask", id, text),
        "plan-accept" => plan_accept(root, id),
        _ => Err(format!(
            "unknown action {action}; actions: {DECIDE_ACTIONS}"
        )),
    }
}

/// The user accepted `plan.md` at the build stage. A history entry and an event only: no
/// stage status changes.
fn plan_accept(root: &Path, id: &str) -> Result<Value, String> {
    traced(
        root,
        "ask",
        "plan.accepted",
        Some(id),
        Some("build"),
        || {
            let path = intent_dir(root, id).join("plan.md");
            let mut fixed = None;
            let (_, st) = state_file::change::<_, String>(root, id, |st| {
                let cur = current(st);
                if cur != "build" {
                    return Err(format!(
                        "plan-accept needs the build stage; {id} is at stage {cur}"
                    ));
                }
                if !path.is_file() {
                    return Err(format!(
                        "{} does not exist; write it first",
                        util::rel(root, &path)
                    ));
                }
                // The version of the first read is the one the person accepts.
                let hash = file_hash(&path);
                if *fixed.get_or_insert_with(|| hash.clone()) != hash {
                    return Err("plan.md changed meanwhile; read it and accept it again".into());
                }
                log(st, "ask", "plan-accept", "build", None);
                Ok(Change::save(()).while_same(path.clone(), hash))
            })?;
            Ok(json!({
                "id": id, "stage": "build", "status": status_of(&st, "build"),
                "action": "Plan accepted. Run pass 2: the builder implements plan.md.",
            }))
        },
    )
}

/// `status` for the board: every stage row carries `policy`, `revision`, `extensions` (the
/// recorded revisions) and `ext_stale` (null when absent); `repos` (`[]` until Design freezes it)
/// carries `pr`, `ci` and `pr_error` as null (filled by `pr_status::attach`); plus `runner`,
/// `ask` (the newest questions and the answers file, `ask::view`), and `removal` (the newest
/// finished removal of its worktrees, or null).
/// The release decision of a `review.md`: the first word of its `## Release decision` section,
/// one of `ready`, `ready-with-risks` or `not-ready` (backticks, bold and case ignored).
pub fn release_decision(review: &str) -> Option<&'static str> {
    let mut lines = review.lines();
    lines.find(|l| {
        l.trim_start()
            .strip_prefix("## ")
            .is_some_and(|h| h.trim().eq_ignore_ascii_case("release decision"))
    })?;
    let body = lines
        .take_while(|l| !l.trim_start().starts_with("## "))
        .find(|l| !l.trim().is_empty())?;
    let word: String = body
        .trim()
        .trim_start_matches(['-', '*', ' ', '`'])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect::<String>()
        .to_ascii_lowercase();
    ["ready-with-risks", "not-ready", "ready"]
        .into_iter()
        .find(|d| *d == word)
}

/// When a stage was approved or skipped, else last reported; `None` while it is pending.
fn completed_at<'a>(st: &'a Value, stage: &str) -> Option<&'a str> {
    if status_of(st, stage) == PENDING {
        return None;
    }
    st["stages"][stage]["at"].as_str().or_else(|| {
        let reports = st["history"].as_array()?.iter().rev();
        reports
            .filter(|e| {
                matches!(e["action"].as_str(), Some("report" | "edit")) && e["stage"] == stage
            })
            .find_map(|e| e["at"].as_str())
    })
}

/// Whether the file of an approved stage no longer has its approved version. The hub cannot stop a
/// change on disk, so it is named. An approval from before versions were recorded says nothing.
fn changed_after_approval(root: &Path, id: &str, st: &Value, s: &Stage) -> bool {
    let row = &st["stages"][s.id];
    let Some(approved) = row["revision"]
        .as_str()
        .filter(|_| row["status"] == APPROVED)
    else {
        return false;
    };
    // Build's version is `build:<code>:plan:<file>`.
    let approved = approved
        .rsplit_once("plan:")
        .map_or(approved, |(_, file)| file);
    file_hash(&intent_dir(root, id).join(s.artifact)).as_deref() != Some(approved)
}

pub fn detail(root: &Path, id: &str) -> Result<Value, String> {
    let mut v = status(root, Some(id))?;
    let st = state(root, id).unwrap_or_default();
    for row in v["stages"].as_array_mut().into_iter().flatten() {
        if let Some(x) = row["stage"]
            .as_str()
            .and_then(|s| st["stages"][s].get("extensions"))
        {
            row["extensions"] = x.clone();
        }
        for k in ["policy", "revision", "extensions", "ext_stale"] {
            if row.get(k).is_none() {
                row[k] = Value::Null;
            }
        }
        if let Some(s) = row["stage"].as_str().and_then(stages::get) {
            row["at"] = json!(completed_at(&st, s.id));
            row["edited"] = st["stages"][s.id]["edited"].clone();
            row["file_changed"] = json!(changed_after_approval(root, id, &st, s));
            row["proof"] = proof::of(root, id, &st, s);
            if s.id == "build" && row["status"] != PENDING {
                row["proof"]["work"] = changes::stage_work(root, &st, s.id);
            }
        }
    }
    let mut repos = v.get("repos").cloned().unwrap_or_else(|| json!([]));
    for r in repos.as_array_mut().into_iter().flatten() {
        for k in crate::pr_status::FIELDS {
            r[k] = match k {
                "failed" | "pending" => json!([]),
                _ => Value::Null,
            };
        }
    }
    // Local git only, so the page can say what is not pushed even when GitHub cannot be read.
    changes::attach(root, &st, &mut repos);
    v["repos"] = repos;
    let review = stages::get("deploy").map(|s| intent_dir(root, id).join(s.artifact));
    v["release_decision"] = json!(review
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| release_decision(&t)));
    v["runner"] = crate::runner::view(root, id);
    v["ask"] = crate::ask::view(root, id);
    // The page warns when the model of the current stage does not see the task's images.
    if let Some(seen) = stages::get(current(&st)).and_then(|s| task_images(root, &st, s)) {
        v["task_images"] = json!({"count": seen.images.len(), "model": seen.model,
            "support": seen.sees.as_str()});
    }
    v["removal"] = json!(crate::removal::last(root, id).unwrap_or_default());
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::state_file::{put as save, read as load};

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-intent-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d.canonicalize().unwrap()
    }

    fn set_gates(root: &Path, over: &[(&str, &str)]) {
        let mut g: Map<String, Value> = config::DEFAULT_GATES
            .iter()
            .map(|(k, v)| ((*k).into(), json!(v)))
            .collect();
        for (k, v) in over {
            g.insert((*k).into(), json!(v));
        }
        let mut cfg = Map::new();
        cfg.insert("gates".into(), Value::Object(g));
        config::write(root, &cfg).unwrap();
        // A hub needs a repo for the Design Affected repos table (P2c R7).
        std::fs::write(
            repos::path(root),
            r#"{"repos":[{"name":"app","github":"acme/app","description":"App"}]}"#,
        )
        .unwrap();
    }

    pub(crate) fn write_artifact(root: &Path, id: &str, stage: &str) {
        let s = stages::get(stage).unwrap();
        let mut text = format!("# {stage}\n");
        for h in s.headings() {
            text += &format!("\n## {h}\nContent for {h}.\n");
        }
        if stage == "design" && config::hub_mode(root).unwrap_or(false) {
            text += "\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n| app | test | 1 |\n";
        }
        std::fs::write(intent_dir(root, id).join(s.artifact), text).unwrap();
    }

    fn new_intent(root: &Path, title: &str) -> String {
        start(root, "cli", title, None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// An intent with Design `ready`; returns `(id, revision)`.
    fn at_design(root: &Path, title: &str) -> (String, String) {
        let id = new_intent(root, title);
        write_artifact(root, &id, "plan");
        report(root, "cli", Some(&id), "plan").unwrap();
        approve(root, &id, "plan", None).unwrap();
        write_artifact(root, &id, "design");
        let rev = report(root, "cli", Some(&id), "design").unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        (id, rev)
    }

    /// AC12, and no path for a session whose copies could not be deleted later.
    #[test]
    fn brief_names_task_images_by_support() {
        let root = tmp("task-images");
        std::fs::write(repos::path(&root), r#"{"repos":[]}"#).unwrap();
        let png = images::tests::png(2, 2, 3);
        let image = images::store_draft(&root, "a.png", &png, 1).unwrap();
        let text = format!("![a.png](hub-image:{})", image.id);
        let t = task::new(&root, "T", &text, task::TaskType::Bug, vec![]).unwrap();
        let task = t["id"].as_str().unwrap();
        let id = task::add_intent(&root, "cli", task, "Fix", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mark = |marks: Value| {
            let mut cfg = config::load(&root).unwrap();
            cfg.insert(
                "ai".into(),
                json!({"active": "gw", "profiles": {"gw": {"kind": "endpoint", "auth": "bearer",
                    "base_url": "https://gw.example", "default_model": "m-1",
                    "models": {"opus": "m-1", "sonnet": "m-1"}, "image_marks": marks}}}),
            );
            config::write(&root, &cfg).unwrap();
        };
        let brief = || next(&root, "cli", Some(&id)).unwrap()["task"].clone();
        let run = |session: &str| {
            runner::update(&root, &id, |r| -> Result<runner::Run, ()> {
                let mut r = r.unwrap();
                (r.state, r.session) = ("running".into(), Some(session.to_owned()));
                Ok(r)
            })
            .unwrap()
            .unwrap();
        };
        let record = |session: &str| {
            let s = images::Session {
                task: task.to_owned(),
                session: session.to_owned(),
                config: "/none".into(),
                tmp: "/none".into(),
            };
            images::record_session(&root, &s).unwrap();
        };
        mark(json!({}));
        run("s-1");
        // Started before the task had images: a later `next` gives no path.
        let late = brief();
        assert_eq!(late["images"], json!([{"name": "a.png", "path": null}]));
        assert!(late["image_note"]
            .as_str()
            .unwrap()
            .contains("did not start with them"));

        record("s-1");
        let path = task_image_path(&root, task);
        for (marks, support, path, note) in [
            (
                json!({}),
                "unknown",
                json!(path),
                "not known whether m-1 sees images",
            ),
            (
                json!({"m-1": {"value": "yes", "by": "x", "at": "1"}}),
                "yes",
                json!(path),
                "opens each image with Read",
            ),
            (
                json!({"m-1": {"value": "no", "by": "x", "at": "1"}}),
                "no",
                Value::Null,
                "m-1 cannot see images",
            ),
        ] {
            mark(marks);
            let got = brief();
            assert_eq!(got["image_support"], support);
            assert_eq!(got["images"], json!([{"name": "a.png", "path": path}]));
            assert!(got["image_note"].as_str().unwrap().contains(note), "{got}");
        }
        run("s-2");
        mark(json!({}));
        assert_eq!(brief()["images"][0]["path"], Value::Null);
        // Without images the brief is as before.
        let description = Some(String::new());
        let edit = task::Edit {
            description,
            ..task::Edit::default()
        };
        task::update(&root, task, edit).unwrap();
        assert!(brief().get("images").is_none() && brief().get("image_support").is_none());
    }

    fn task_image_path(root: &Path, task: &str) -> String {
        let image = &images::of_task(root, task).unwrap()[0];
        image.path(root).unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn release_decision_reads_first_word_of_its_section() {
        let r = |body: &str| {
            release_decision(&format!("# Review\n\n## CI status\nnot-ready here\n\n## Release decision\n{body}\n\n## Next\nready\n"))
        };
        assert_eq!(r("not-ready — DB tests never ran."), Some("not-ready"));
        assert_eq!(r("**Ready-with-risks**: x"), Some("ready-with-risks"));
        assert_eq!(r("`ready`"), Some("ready"));
        assert_eq!(r("- ready"), Some("ready"));
        assert_eq!(r("readyish"), None);
        assert_eq!(r(""), None);
        assert_eq!(release_decision("## Other\nready"), None);
    }

    /// `gate_back` is bound like `gate` and goes back like `back`, recording where it came from.
    #[test]
    fn gate_back_binds_revision_and_resets() {
        let root = tmp("gate-back");
        let (id, rev) = at_design(&root, "go back");
        let refused = |to: &str, r: &str, reason: &str| {
            gate_back(&root, "board", &id, "design", r, to, reason)
                .unwrap_err()
                .code
        };
        let before = bytes(&root);
        assert_eq!(refused("plan", &rev, " "), "reason_required");
        assert_eq!(refused("design", &rev, "x"), "bad_back_stage");
        assert_eq!(refused("build", &rev, "x"), "bad_back_stage");
        assert_eq!(refused("nope", &rev, "x"), "unknown_stage");
        assert_eq!(refused("plan", "fnv1a64:0:0", "x"), "stale_revision");
        assert_eq!(
            gate_back(&root, "board", &id, "plan", &rev, "plan", "x")
                .unwrap_err()
                .code,
            "bad_back_stage"
        );
        assert_eq!(bytes(&root), before, "refusals change nothing");
        let v = gate_back(&root, "board", &id, "design", &rev, "plan", " widen scope ").unwrap();
        assert_eq!(
            (&v["stage"], &v["status"]),
            (&json!("plan"), &json!("pending"))
        );
        let st = load(&root, &id).unwrap();
        assert_eq!(current(&st), "plan");
        assert_eq!(st["stages"]["plan"]["note"], "back: widen scope");
        let h = last_history(&root, &id);
        assert_eq!(
            (
                &h["action"],
                &h["stage"],
                &h["from"],
                &h["revision"],
                &h["via"]
            ),
            (
                &json!("back"),
                &json!("plan"),
                &json!("design"),
                &json!(rev),
                &json!("board")
            )
        );
    }

    fn bytes(root: &Path) -> Vec<Vec<u8>> {
        let mut v: Vec<_> = std::fs::read_dir(intents_dir(root))
            .unwrap()
            .flatten()
            .map(|e| {
                (
                    e.file_name(),
                    std::fs::read(e.path().join("state.json")).unwrap(),
                )
            })
            .collect();
        v.sort();
        v.into_iter().map(|(_, b)| b).collect()
    }

    fn last_history(root: &Path, id: &str) -> Value {
        load(root, id).unwrap()["history"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone()
    }

    /// Precedence: the intent's model > the agent's configured model > the agent default.
    #[test]
    fn set_model_overrides_config_until_default() {
        let root = tmp("model");
        let id = new_intent(&root, "Model");
        config::write(
            &root,
            json!({"agents": {"dtech-aidlc-loop-manager": "haiku", "dtech-aidlc-planner": "haiku"}})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let session =
            |root: &Path| model_for(root, &load(root, &id).unwrap(), "dtech-aidlc-loop-manager");
        assert_eq!(session(&root).unwrap(), ("haiku".into(), "config"));
        assert!(set_model(&root, "cli", &id, "gpt 4")
            .unwrap_err()
            .starts_with("invalid model"));
        assert_eq!(
            set_model(&root, "board", &id, "claude-fable-5-2").unwrap(),
            json!({"id": id, "model": "claude-fable-5-2"})
        );
        assert_eq!(
            session(&root).unwrap(),
            ("claude-fable-5-2".into(), "intent")
        );
        // The stage agent keeps its configured model.
        let brief = next(&root, "cli", Some(&id)).unwrap();
        assert_eq!(
            (&brief["model"], &brief["model_source"]),
            (&json!("haiku"), &json!("config"))
        );
        assert_eq!(
            status(&root, Some(&id)).unwrap()["model"],
            "claude-fable-5-2"
        );
        let h = last_history(&root, &id);
        assert_eq!(
            (&h["action"], &h["stage"], &h["via"], &h["note"]),
            (
                &json!("model"),
                &json!("plan"),
                &json!("board"),
                &json!("claude-fable-5-2")
            )
        );
        let entries = || {
            load(&root, &id).unwrap()["history"]
                .as_array()
                .unwrap()
                .len()
        };
        let before = entries();
        set_model(&root, "cli", &id, "claude-fable-5-2").unwrap();
        assert_eq!(entries(), before, "an unchanged model writes nothing");
        assert_eq!(
            set_model(&root, "cli", &id, "default").unwrap(),
            json!({"id": id, "model": null})
        );
        assert!(load(&root, &id).unwrap().get("model").is_none());
        assert_eq!(session(&root).unwrap(), ("haiku".into(), "config"));
        assert!(set_model(&root, "cli", "nope-1", "opus")
            .unwrap_err()
            .starts_with("no intent"));
    }

    #[test]
    fn gate_codes_table() {
        let root = tmp("codes");
        set_gates(&root, &[]);
        let (id, rev) = at_design(&root, "a");
        let pending = new_intent(&root, "b");
        let closed = new_intent(&root, "c");
        close(&root, &closed, "gone").unwrap();
        let long = "x".repeat(2001);
        type Case<'a> = (
            &'a str,
            &'a str,
            &'a str,
            Option<&'a str>,
            Option<&'a str>,
            u16,
            &'a str,
        );
        let cases: Vec<Case> = vec![
            (
                &id,
                "design",
                "maybe",
                Some(&rev),
                None,
                400,
                "bad_decision",
            ),
            (
                &id,
                "ship",
                "approve",
                Some(&rev),
                None,
                400,
                "unknown_stage",
            ),
            (
                &id,
                "design",
                "reject",
                Some(&rev),
                Some("  "),
                400,
                "reason_required",
            ),
            (
                &id,
                "design",
                "approve",
                Some(&rev),
                Some(&long),
                400,
                "reason_too_long",
            ),
            (
                "nope",
                "design",
                "approve",
                Some(&rev),
                None,
                404,
                "no_intent",
            ),
            (
                "BAD..",
                "design",
                "approve",
                Some(&rev),
                None,
                404,
                "no_intent",
            ),
            (
                &closed,
                "plan",
                "approve",
                Some("r"),
                None,
                409,
                "intent_closed",
            ),
            (
                &id,
                "plan",
                "approve",
                Some(&rev),
                None,
                409,
                "not_current_stage",
            ),
            (
                &pending,
                "plan",
                "approve",
                Some("r"),
                None,
                409,
                "not_ready",
            ),
            (
                &id,
                "design",
                "approve",
                Some("wrong"),
                None,
                409,
                "stale_revision",
            ),
            (
                &id,
                "design",
                "approve",
                Some(&rev),
                None,
                409,
                "policy_delegated",
            ),
        ];
        let before = bytes(&root);
        for (i, s, d, r, why, status, code) in cases {
            let e = gate(&root, "board", i, s, d, r, why).unwrap_err();
            assert_eq!(
                (e.status, e.code),
                (status, code),
                "{i} {s} {d}: {}",
                e.message
            );
            assert_eq!(bytes(&root), before, "{code} changed state");
        }
        // Legacy messages stay 2.14.0's.
        assert_eq!(
            String::from(gate(&root, "cli", &closed, "plan", "approve", None, None).unwrap_err()),
            format!("{closed} is at stage closed, not plan")
        );
        assert_eq!(
            String::from(
                gate(&root, "cli", &closed, "plan", "reject", None, Some("x")).unwrap_err()
            ),
            format!("{closed} is closed")
        );
        assert_eq!(
            String::from(gate(&root, "cli", &id, "design", "reject", None, Some(" ")).unwrap_err()),
            "reject needs a note that says what to change"
        );
        // The CLI may decide a delegated stage.
        gate(&root, "cli", &id, "design", "approve", Some(&rev), None).unwrap();
    }

    /// P2d AC8: every Affected repos error at Design names Settings → Repos, also the 409 at freeze.
    #[test]
    fn affected_errors_name_settings() {
        let root = tmp("affected-hint");
        set_gates(&root, &[("design", "human")]);
        let (id, _) = at_design(&root, "a");
        let spec = intent_dir(&root, &id).join("spec.md");
        let good = std::fs::read_to_string(&spec).unwrap();
        let base = good.split("\n## Affected repos").next().unwrap().to_owned();
        let ghost = format!("{base}\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n| ghost | x | 1 |\n");
        let other = new_intent(&root, "b");
        write_artifact(&root, &other, "plan");
        report(&root, "cli", Some(&other), "plan").unwrap();
        approve(&root, &other, "plan", None).unwrap();
        let other_spec = intent_dir(&root, &other).join("spec.md");
        for text in [
            base.clone(),
            format!("{base}\n## Affected repos\n"),
            ghost.clone(),
        ] {
            std::fs::write(&other_spec, &text).unwrap();
            let e = report(&root, "cli", Some(&other), "design").unwrap_err();
            assert!(e.contains("Settings → Repos"), "{e}");
        }
        // No revision (the CLI form), so the edited spec reaches the freeze instead of a stale check.
        std::fs::write(&spec, &ghost).unwrap();
        let e = gate(&root, "cli", &id, "design", "approve", None, None).unwrap_err();
        assert_eq!(
            (e.status, e.code),
            (409, "affected_repos_invalid"),
            "{}",
            e.message
        );
        assert!(e.message.contains("Settings → Repos"), "{}", e.message);
    }

    #[test]
    fn gate_history_fields() {
        let root = tmp("history");
        set_gates(&root, &[("design", "human")]);
        let (id, rev) = at_design(&root, "a");
        let out = gate(
            &root,
            "board",
            &id,
            "design",
            "approve",
            Some(&rev),
            Some("ok"),
        )
        .unwrap();
        assert_eq!(out["revision"], json!(rev));
        let h = last_history(&root, &id);
        for (k, v) in [
            ("action", json!("approve")),
            ("decision", json!("approve")),
            ("actor", json!("local")),
            ("via", json!("board")),
            ("origin", json!("app")),
            ("revision", json!(rev)),
            ("reason", json!("ok")),
            ("note", json!("ok")),
        ] {
            assert_eq!(h[k], v, "{k}");
        }
        assert!(h["at"].is_string());
        let e = &load(&root, &id).unwrap()["stages"]["design"];
        for (k, v) in [
            ("status", json!("approved")),
            ("origin", json!("app")),
            ("revision", json!(rev)),
            ("policy", json!("human")),
        ] {
            assert_eq!(e[k], v, "{k}");
        }
    }

    #[test]
    fn legacy_revision_is_stored_expected() {
        let root = tmp("legacy");
        let (id, rev) = at_design(&root, "a");
        approve(&root, &id, "design", None).unwrap();
        let h = last_history(&root, &id);
        assert_eq!(
            (h["via"].clone(), h["revision"].clone(), h["reason"].clone()),
            (json!("cli"), json!(rev), Value::Null)
        );
        assert_eq!(
            load(&root, &id).unwrap()["stages"]["design"]["revision"],
            json!(rev)
        );
        let out = reject(&root, &id, "design", "redo").unwrap();
        assert_eq!(out["revision"], json!(rev));
        let h = last_history(&root, &id);
        assert_eq!(
            (
                h["action"].clone(),
                h["revision"].clone(),
                h["reason"].clone()
            ),
            (json!("reject"), json!(rev), json!("redo"))
        );
        assert_eq!(
            load(&root, &id).unwrap()["stages"]["design"]["note"],
            "rejected: redo"
        );
    }

    /// A hub with remotes `a`, `b`, a task intent `x` with both frozen and prepared; `(hub, st)`.
    fn frozen_build(name: &str) -> (PathBuf, Value) {
        use crate::worktree::tests as w;
        let t = w::tmp(name);
        w::remote(&t, "acme/a");
        w::remote(&t, "acme/b");
        let hub = t.join("hub");
        std::fs::create_dir_all(intent_dir(&hub, "x")).unwrap();
        std::fs::write(
            repos::path(&hub),
            r#"{"repos":[{"name":"a","github":"acme/a"},{"name":"b","github":"acme/b"}]}"#,
        )
        .unwrap();
        std::fs::write(intent_dir(&hub, "x").join("plan.md"), "# plan\n").unwrap();
        let st = json!({"id": "x", "repos": [
            {"name": "a", "why": "w", "deploy_order": 1, "branch": "aidlc/x"},
            {"name": "b", "why": "w", "deploy_order": 2, "branch": "aidlc/x"},
        ]});
        let frozen = crate::worktree::frozen(&hub, &st).unwrap();
        crate::worktree::prepare(&hub, "x", &frozen, &w::github_url(&t), &w::no_maintenance())
            .unwrap();
        (hub, st)
    }

    #[test]
    fn build_revision_tracks_worktrees() {
        use crate::worktree::tests::sh;
        let (hub, st) = frozen_build("buildrev");
        let wt = |n: &str| hub.join(".dtech-aidlc/worktrees/x").join(n);
        let rev = |st: &Value| build_revision(&hub, "x", st).unwrap();
        let r0 = rev(&st);
        assert!(r0.starts_with("build:fnv1a64:"), "{r0}");
        assert_eq!(rev(&st), r0);
        let mut reversed = st.clone();
        reversed["repos"].as_array_mut().unwrap().reverse();
        assert_eq!(rev(&reversed), r0);
        std::fs::write(wt("b").join("README.md"), "changed\n").unwrap();
        let r1 = rev(&st);
        assert_ne!(r1, r0);
        std::fs::write(wt("a").join("new.txt"), "new\n").unwrap();
        let r2 = rev(&st);
        assert_ne!(r2, r1);
        sh(&wt("a"), &["add", "new.txt"]);
        sh(&wt("a"), &["commit", "-q", "-m", "new"]);
        let r3 = rev(&st);
        assert_ne!(r3, r2);
        assert_eq!(rev(&st), r3);
    }

    #[test]
    fn build_revision_fails_closed() {
        let (hub, st) = frozen_build("buildrev-closed");
        std::fs::remove_dir_all(hub.join(".dtech-aidlc/worktrees/x/a")).unwrap();
        let e = build_revision(&hub, "x", &st).unwrap_err();
        assert!(e.contains("a: worktree") && e.contains("missing"), "{e}");
    }

    /// Commits `rel` = `text` in the work repo of `acme/<name>`, pushes it and fetches it into
    /// the hub base clone; returns the base clone's new `origin/main`.
    fn push_file(hub: &Path, name: &str, rel: &str, text: Option<&str>) -> String {
        use crate::worktree::tests::sh;
        let work = hub.parent().unwrap().join("work/acme").join(name);
        let p = work.join(rel);
        match text {
            Some(t) => {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, t).unwrap();
            }
            None => std::fs::remove_file(&p).unwrap(),
        }
        sh(&work, &["add", "-A"]);
        sh(&work, &["commit", "-q", "-m", rel]);
        sh(&work, &["push", "-q", "origin", "main"]);
        let clone = hub.join(".dtech-aidlc/repos").join(name);
        sh(&clone, &["fetch", "-q", "origin"]);
        sh(&clone, &["rev-parse", "origin/main"])
    }

    /// Marks `root` as a hub: config.json with the default `gates` (what `config::hub_mode` checks).
    fn hub_config(root: &Path) {
        let g: Map<String, Value> = config::DEFAULT_GATES
            .iter()
            .map(|(k, v)| ((*k).into(), json!(v)))
            .collect();
        config::write(
            root,
            &Map::from_iter([("gates".to_owned(), Value::Object(g))]),
        )
        .unwrap();
    }

    /// `frozen_build` as a hub (`gates: {}`) with `x` at Build saved on disk (no bases yet).
    pub(crate) fn at_build(name: &str) -> PathBuf {
        let (hub, mut st) = frozen_build(name);
        hub_config(&hub);
        st["title"] = json!("X");
        st["stages"] = json!({"plan": {"status": "approved"}, "design": {"status": "approved"}});
        save(&hub, &mut st).unwrap();
        hub
    }

    /// Sets each frozen row's `base` to its base clone's `origin/main`; returns the saved state.
    pub(crate) fn set_bases(hub: &Path) -> Value {
        let mut st = load(hub, "x").unwrap();
        for r in st["repos"].as_array_mut().unwrap() {
            let n = r["name"].as_str().unwrap().to_owned();
            r["base"] = json!(crate::worktree::tests::sh(
                &hub.join(".dtech-aidlc/repos").join(n),
                &["rev-parse", "origin/main"]
            ));
        }
        save(hub, &mut st).unwrap();
        st
    }

    /// P2d AC10: at Plan and Design a hub brief has hub layers only, even when a hinted repo's
    /// `origin/main` carries an extension for that stage.
    #[test]
    fn hub_plan_design_layers() {
        use crate::worktree::tests as w;
        let t = w::tmp("ext-plan-design");
        w::remote(&t, "acme/a");
        let hub = t.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc/agents")).unwrap();
        std::fs::create_dir_all(hub.join(".dtech-aidlc/templates")).unwrap();
        hub_config(&hub);
        std::fs::write(
            repos::path(&hub),
            r#"{"repos":[{"name":"a","github":"acme/a"}]}"#,
        )
        .unwrap();
        crate::worktree::ensure_clone(&hub, &w::repo("a", None), &w::github_url(&t), &[]).unwrap();
        push_file(
            &hub,
            "a",
            ".dtech-aidlc/templates/design.md",
            Some("## Repo design\nr\n"),
        );
        std::fs::write(
            hub.join(".dtech-aidlc/agents/dtech-aidlc-planner.md"),
            "Hub planner.\n",
        )
        .unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
            "Hub designer.\n",
        )
        .unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/templates/design.md"),
            "## Hub design\nh\n",
        )
        .unwrap();
        let task = task::new(&hub, "T", "", task::TaskType::Feature, vec!["a".into()]).unwrap()
            ["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let id = task::add_intent(&hub, "cli", &task, "X", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let check = |stage: &str, agent_text: &str| {
            let b = next(&hub, "cli", Some(&id)).unwrap();
            assert_eq!(b["stage"], stage);
            let layers = b["extensions"]["layers"].as_array().unwrap();
            assert!(
                !layers.is_empty() && layers.iter().all(|l| l["layer"] == "hub"),
                "{b}"
            );
            assert!(
                layers
                    .iter()
                    .any(|l| l["kind"] == "agent" && l["text"] == agent_text),
                "{b}"
            );
            assert!(b["extensions"]["repo"].is_null(), "{b}");
            assert!(!b["template"].as_str().unwrap().contains("## Repo design"));
            b
        };
        check("plan", "Hub planner.\n");
        write_artifact(&hub, &id, "plan");
        report(&hub, "cli", Some(&id), "plan").unwrap();
        approve(&hub, &id, "plan", None).unwrap();
        let b = check("design", "Hub designer.\n");
        assert!(b["template"].as_str().unwrap().contains("## Hub design"));
        assert!(b["headings"]
            .as_array()
            .unwrap()
            .contains(&json!("Hub design")));
    }

    /// P2d AC11: at Build the layers are standard, hub, then the frozen repos in order, read at
    /// their recorded bases; agent entries carry their text.
    #[test]
    fn hub_build_layer_order() {
        let hub = at_build("ext-build-order");
        std::fs::create_dir_all(hub.join(".dtech-aidlc/agents")).unwrap();
        std::fs::create_dir_all(hub.join(".dtech-aidlc/templates")).unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/agents/dtech-aidlc-builder.md"),
            "Agent hub.\n",
        )
        .unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/templates/build.md"),
            "## From hub\nh\n",
        )
        .unwrap();
        push_file(
            &hub,
            "a",
            ".dtech-aidlc/templates/build.md",
            Some("## From a\nx\n"),
        );
        push_file(
            &hub,
            "a",
            ".dtech-aidlc/agents/dtech-aidlc-builder.md",
            Some("Agent a.\n"),
        );
        push_file(
            &hub,
            "b",
            ".dtech-aidlc/templates/build.md",
            Some("## From b\ny\n"),
        );
        let st = set_bases(&hub);
        let b = brief(&hub, &st).unwrap();
        let tpl = b["template"].as_str().unwrap();
        let last_std = format!(
            "## {}",
            stages::get("build").unwrap().headings().last().unwrap()
        );
        let std_end = tpl.find(&last_std).unwrap();
        let (h, ra, rb) = (
            tpl.find("## From hub").unwrap(),
            tpl.find("## From a").unwrap(),
            tpl.find("## From b").unwrap(),
        );
        assert!(std_end < h && h < ra && ra < rb, "{tpl}");
        let heads: Vec<&str> = b["headings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(heads[heads.len() - 3..], ["From hub", "From a", "From b"]);
        let layers = b["extensions"]["layers"].as_array().unwrap();
        let a_base = st["repos"][0]["base"].clone();
        let row = |layer: &str, repo: Option<&str>, kind: &str| {
            layers
                .iter()
                .find(|l| {
                    l["layer"] == layer && l["kind"] == kind && repo.is_none_or(|r| l["repo"] == r)
                })
                .unwrap_or_else(|| panic!("{layer} {kind} in {b}"))
                .clone()
        };
        let a_tpl = row("repo", Some("a"), "template");
        assert_eq!(
            (a_tpl["base"].clone(), a_tpl["path"].clone()),
            (a_base.clone(), json!(".dtech-aidlc/templates/build.md"))
        );
        assert!(a_tpl.get("text").is_none());
        assert_eq!(row("repo", Some("a"), "agent")["text"], "Agent a.\n");
        assert_eq!(row("hub", None, "agent")["text"], "Agent hub.\n");
        assert_eq!(
            row("repo", Some("b"), "template")["base"],
            st["repos"][1]["base"]
        );
        assert!(b["extensions"]["repo"].is_string() && b["extensions"]["hub"].is_string());
        assert_eq!(
            b["agent_extension"],
            ".dtech-aidlc/agents/dtech-aidlc-builder.md"
        );
    }

    /// P2d AC12: the base is recorded once, at the fork point; branch commits, working-copy
    /// edits and later origin commits never change what the repo layer reads.
    #[test]
    fn base_pinned_across_origin_commits() {
        use crate::worktree::tests::{github_url, sh};
        let hub = at_build("base-pin");
        let t = hub.parent().unwrap().to_path_buf();
        let wt = hub.join(".dtech-aidlc/worktrees/x/a");
        let tpl = ".dtech-aidlc/templates/build.md";
        push_file(&hub, "a", tpl, Some("## Base\nx\n"));
        // As if the worktree had been created now: its branch starts at origin/main.
        sh(&wt, &["merge", "-q", "--ff-only", "origin/main"]);
        record_bases(&hub, "x").unwrap();
        let base0 = load(&hub, "x").unwrap()["repos"][0]["base"].clone();
        assert_eq!(base0.as_str().unwrap(), sh(&wt, &["rev-parse", "HEAD"]));
        std::fs::write(wt.join(tpl), "## Branch\nz\n").unwrap();
        sh(&wt, &["commit", "-q", "-am", "branch edit"]);
        std::fs::remove_file(wt.join(tpl)).unwrap();
        push_file(&hub, "a", tpl, Some("## Later\ny\n"));
        let st = load(&hub, "x").unwrap();
        crate::worktree::prepare(
            &hub,
            "x",
            &crate::worktree::frozen(&hub, &st).unwrap(),
            &github_url(&t),
            &[],
        )
        .unwrap();
        record_bases(&hub, "x").unwrap();
        let st = load(&hub, "x").unwrap();
        assert_eq!(st["repos"][0]["base"], base0);
        assert!(
            extension::valid_base(st["repos"][1]["base"].as_str().unwrap()),
            "{st}"
        );
        let tpl_text = brief(&hub, &st).unwrap()["template"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            tpl_text.contains("## Base")
                && !tpl_text.contains("## Later")
                && !tpl_text.contains("## Branch"),
            "{tpl_text}"
        );
    }

    /// P2d AC12b (record half): an invalid stored base is refused, never passed to git and never
    /// replaced.
    #[test]
    fn record_bases_refuses_invalid() {
        let hub = at_build("base-invalid");
        let x = hub.parent().unwrap().join("x");
        for bad in [
            format!("--output={}", x.display()),
            "HEAD".into(),
            "a".repeat(39),
        ] {
            let mut st = load(&hub, "x").unwrap();
            st["repos"][0]["base"] = json!(bad);
            save(&hub, &mut st).unwrap();
            let before = std::fs::read(intent_dir(&hub, "x").join("state.json")).unwrap();
            let e = record_bases(&hub, "x").unwrap_err();
            assert_eq!(e, "repo a: invalid base commit in state.json", "{bad}");
            assert_eq!(
                std::fs::read(intent_dir(&hub, "x").join("state.json")).unwrap(),
                before,
                "{bad}"
            );
        }
        assert!(!x.exists());
    }

    /// `at_build` with a hub `templates/build.md`, two commits of a repo agent file on `a`, bases recorded
    /// and Build reported; returns `(hub, review revision)`.
    fn build_ready(name: &str) -> (PathBuf, String) {
        let hub = at_build(name);
        std::fs::create_dir_all(hub.join(".dtech-aidlc/templates")).unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/templates/build.md"),
            "## Hub part\nx\n",
        )
        .unwrap();
        push_file(
            &hub,
            "a",
            ".dtech-aidlc/agents/dtech-aidlc-builder.md",
            Some("Agent a v1.\n"),
        );
        push_file(
            &hub,
            "a",
            ".dtech-aidlc/agents/dtech-aidlc-builder.md",
            Some("Agent a v2.\n"),
        );
        set_bases(&hub);
        write_artifact(&hub, "x", "build");
        let plan = intent_dir(&hub, "x").join("plan.md");
        std::fs::write(
            &plan,
            std::fs::read_to_string(&plan).unwrap() + "\n## Hub part\nDone.\n",
        )
        .unwrap();
        report(&hub, "cli", Some("x"), "build").unwrap();
        let rev = load(&hub, "x").unwrap()["stages"]["build"]["review_revision"]
            .as_str()
            .unwrap()
            .to_owned();
        (hub, rev)
    }

    fn assert_ext_stale(hub: &Path, rev: &str, stale: bool) {
        let row = status(hub, Some("x")).unwrap()["stages"][2].clone();
        assert_eq!(row["stage"], "build");
        assert_eq!(row["ext_stale"] == true, stale, "{row}");
        let b = next(hub, "cli", Some("x")).unwrap();
        assert_eq!(
            b["stale"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p.as_str().unwrap().ends_with("/plan.md")),
            stale,
            "{b}"
        );
        if stale {
            assert_eq!(row["note"], "stale: extensions changed");
            assert!(
                b["action"].as_str().unwrap().contains("Stale, rewrite"),
                "{b}"
            );
            let e = gate(hub, "board", "x", "build", "approve", Some(rev), None).unwrap_err();
            assert_eq!((e.status, e.code), (409, "stale_revision"));
            assert_eq!(
                agent_review(hub, "x", "build", "approve", rev, None).unwrap_err(),
                "review evidence is stale: extensions changed since report"
            );
        }
    }

    /// P2d AC14: a hub file edit, or another recorded base, makes the ready stage stale.
    #[test]
    fn ext_stale_after_hub_edit() {
        let (hub, rev) = build_ready("ext-stale");
        assert_ext_stale(&hub, &rev, false);
        let tpl = hub.join(".dtech-aidlc/templates/build.md");
        std::fs::write(&tpl, "## Hub part\nchanged\n").unwrap();
        assert_ext_stale(&hub, &rev, true);
        std::fs::write(&tpl, "## Hub part\nx\n").unwrap();
        assert_ext_stale(&hub, &rev, false);
        let mut st = load(&hub, "x").unwrap();
        let older = crate::worktree::tests::sh(
            &hub.join(".dtech-aidlc/repos/a"),
            &["rev-parse", "origin/main~1"],
        );
        st["repos"][0]["base"] = json!(older);
        save(&hub, &mut st).unwrap();
        assert_ext_stale(&hub, &rev, true);
    }

    /// P2d AC15: the revisions live in state.json (not the runner state) and survive approve.
    #[test]
    fn ext_revisions_in_state_only() {
        let (hub, _) = build_ready("ext-state");
        let st = load(&hub, "x").unwrap();
        let ext = &st["stages"]["build"]["extensions"];
        assert!(
            ext["revision"]
                .as_str()
                .unwrap()
                .starts_with("ext:fnv1a64:"),
            "{st}"
        );
        assert!(
            ext["hub"].is_string()
                && ext["layers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|l| l.get("text").is_none()),
            "{ext}"
        );
        crate::runner::enqueue(&hub, "x", 1).unwrap();
        let rj = crate::runner::load(&hub, "x")
            .unwrap()
            .unwrap()
            .to_json()
            .to_string();
        assert!(!rj.contains("extensions"), "{rj}");
        approve(&hub, "x", "build", None).unwrap();
        let st2 = load(&hub, "x").unwrap();
        assert_eq!(st2["stages"]["build"]["status"], "approved");
        assert_eq!(&st2["stages"]["build"]["extensions"], ext);
        // The badge brief over the same layers: unchanged, with a preview.
        let b = stage_extensions(&hub, "x", "build").unwrap();
        assert_eq!(
            (b["changed"].clone(), b["recorded"].clone()),
            (json!(false), ext.clone())
        );
        assert!(
            b["current"]["preview"]
                .as_str()
                .unwrap()
                .contains("## Hub part"),
            "{b}"
        );
    }

    /// P2d D6: a hub `status` survives invalid extensions; Mode 1 still fails.
    #[test]
    fn status_tolerates_ext_error() {
        let hub = at_build("ext-status");
        std::fs::create_dir_all(hub.join(".dtech-aidlc/templates")).unwrap();
        std::fs::write(hub.join(".dtech-aidlc/templates/build.md"), "## risks\nx\n").unwrap();
        let out = status(&hub, Some("x")).unwrap();
        let e = out["extension_error"].as_str().unwrap();
        assert!(
            e.starts_with(EXT_INVALID) && e.contains("## risks"),
            "{out}"
        );
        assert!(
            out["action"]
                .as_str()
                .unwrap()
                .starts_with("Blocked: extensions invalid:"),
            "{out}"
        );
        assert!(
            out["action"]
                .as_str()
                .unwrap()
                .ends_with("Fix the extension; no side wins automatically."),
            "{out}"
        );
        let root = tmp("ext-status-mode1");
        let id = new_intent(&root, "m");
        std::fs::create_dir_all(root.join(".dtech-aidlc/templates")).unwrap();
        std::fs::write(
            root.join(".dtech-aidlc/templates/plan.md"),
            "preamble\n## X\nx\n",
        )
        .unwrap();
        assert_eq!(
            status(&root, Some(&id)).unwrap_err(),
            "template extension has content before its first ## heading"
        );
    }

    /// AC-B6 (R4): one `blocked` entry with every history field, the reason as its note.
    #[test]
    fn record_block_appends_one_runner_entry() {
        let root = tmp("record-block");
        let id = new_intent(&root, "Blocked once");
        let before = state(&root, &id).unwrap()["history"]
            .as_array()
            .map_or(0, Vec::len);
        record_block(&root, &id, "plan", "stage_timeout 30m exceeded").unwrap();
        let history = state(&root, &id).unwrap()["history"].clone();
        let history = history.as_array().unwrap();
        assert_eq!(history.len(), before + 1);
        let e = history.last().unwrap();
        assert_eq!(
            (&e["action"], &e["stage"], &e["via"], &e["note"]),
            (
                &json!("blocked"),
                &json!("plan"),
                &json!("runner"),
                &json!("stage_timeout 30m exceeded")
            )
        );
        for k in ["at", "by", "origin"] {
            assert!(e.get(k).is_some(), "{k} missing in {e}");
        }
    }

    /// AC-B6 (R4): a missing intent is an error, not a panic, and writes nothing.
    #[test]
    fn record_block_missing_intent_returns_err() {
        let root = tmp("record-block-missing");
        assert!(record_block(&root, "nope", "plan", "x").is_err());
        assert!(!intent_dir(&root, "nope").exists());
    }

    /// P3b AC17: every stage row has the four board keys; frozen repos carry null PR fields.
    #[test]
    fn intent_detail_repos_have_null_pr() {
        let root = tmp("detail");
        let id = start(&root, "cli", "Detail", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = detail(&root, &id).unwrap();
        for row in d["stages"].as_array().unwrap() {
            for k in ["policy", "revision", "extensions", "ext_stale"] {
                assert!(row.get(k).is_some(), "{k} missing in {row}");
            }
        }
        assert_eq!((&d["repos"], &d["runner"]), (&json!([]), &Value::Null));
        let f = intent_dir(&root, &id).join("state.json");
        let mut st: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        st["repos"] = json!([{"name": "a", "branch": format!("aidlc/{id}")}]);
        std::fs::write(&f, st.to_string()).unwrap();
        let d = detail(&root, &id).unwrap();
        assert_eq!(
            d["repos"],
            json!([{"name": "a", "branch": format!("aidlc/{id}"), "pr": null, "ci": null, "pr_error": null, "failed": [], "pending": [], "checked_at": null,
                "commits": null, "uncommitted": 0, "unpushed": null, "ahead": null, "git_error": "a is not in repos.json"}])
        );
        assert!(detail(&root, "nope").is_err());
    }
}

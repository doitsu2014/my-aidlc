//! The intent state machine. One folder per intent under `.dtech-aidlc/intents/<id>/`:
//! `state.json` plus one artifact per stage. Every change is appended to the intent's
//! history and recorded as a telemetry event (trace = intent, span = stage).
//!
//! `start`, `status`, `next` and `report` serve the CLI and the MCP server. The gates
//! (`approve`, `reject`, `back`, `skip`, `close`) are CLI only: a human decides. Claude runs a
//! gate only through `decide`, after the user answered a question; history records `via: ask`.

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
        _ => Err(format!(
            "{} is not a valid intent state",
            util::rel(root, &p)
        )),
    }
}

// Known limit: no file lock; two writers racing on one intent can lose an update. Add a lock
// file if CLI and MCP ever write the same intent at the same moment in practice.
/// Writes the state. The stage that is current gets its gate policy snapshot (spec D7) once,
/// when it opens; a later `gates` change never alters it.
///
/// New in 2.15.0: `save()` reads config.json whenever the intent stays open, so an invalid
/// config.json fails the transition with the config error and writes nothing. In 2.14.0,
/// `approve`, `skip` and agent-review `approve` already failed on it (through `brief()`); the new
/// failures are `start`, `report`, `reject`, `back`, agent-review `reject` and `plan-accept`.
/// `close` and the approve that finishes the last stage take no snapshot and do not read it.
/// Deliberate fail closed (spec D7): a broken config must not drop a human gate.
fn save(root: &Path, st: &mut Value) -> Result<(), String> {
    let cur = current(st);
    if stages::get(cur).is_some() && st["stages"][cur].get("policy").is_none() {
        if let Some(p) = config::gate_policy(root, cur)? {
            st["stages"][cur]["policy"] = json!(p);
        }
    }
    st["stage"] = json!(cur);
    let p = intent_dir(root, &id_of(st)).join("state.json");
    let text = serde_json::to_string_pretty(st).expect("json") + "\n";
    util::write_atomic(&p, &text).map_err(|e| format!("cannot write {}: {e}", util::rel(root, &p)))
}

/// The stage's snapshot policy, else the current config value (an intent from before the hub
/// had `gates`), else none (Mode 1).
fn effective_policy(root: &Path, st: &Value, stage: &str) -> Result<Option<String>, String> {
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
        log(&mut st, via, "start", "plan", None);
        if let Err(e) = save(root, &mut st) {
            let _ = std::fs::remove_dir(dir.join(&id));
            return Err(e);
        }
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
    let st = load(root, id)?;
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
            let revision = if s.id == "build" { &e["review_revision"] } else { &e["revision"] };
            for (k, v) in [("policy", &e["policy"]), ("revision", revision)] {
                if v.is_string() {
                    row[k] = v.clone();
                }
            }
            row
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

fn extension(root: &Path, rel: &str) -> Result<Option<String>, String> {
    let path = root.join(rel);
    if !path.exists() {
        return Ok(None);
    }
    let root_abs = root
        .canonicalize()
        .map_err(|e| format!("cannot resolve project root: {e}"))?;
    let actual = path
        .canonicalize()
        .map_err(|e| format!("cannot read {rel}: {e}"))?;
    if !actual.starts_with(&root_abs) {
        return Err(format!("extension escapes project root: {rel}"));
    }
    let bytes = std::fs::read(&actual).map_err(|e| format!("cannot read {rel}: {e}"))?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("extension is not valid UTF-8: {rel}"))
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
    let agent_rel = format!(".dtech-aidlc/agents/{}.md", s.agent);
    let agent_extension = extension(root, &agent_rel)?;
    let template_rel = format!(".dtech-aidlc/templates/{}.md", s.id);
    let template_extension = extension(root, &template_rel)?;
    let added_headings = match template_extension.as_deref() {
        Some(text) => artifact::extension_headings(text, &s.headings())?,
        None => Vec::new(),
    };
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
    if agent_extension.is_some() {
        inputs.push(agent_rel.clone());
    }
    let output = util::rel(root, &dir.join(s.artifact));
    let stale: Vec<String> = STAGES
        .iter()
        .filter(|x| st["stages"][x.id]["stale"] == true)
        .map(|x| util::rel(root, &dir.join(x.artifact)))
        .collect();
    let mut action = if status == READY {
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
    Ok(json!({
        "id": id, "title": title, "stage": cur, "status": status,
        "agent": s.agent, "model": model, "model_source": source, "command": s.command(),
        "inputs": inputs, "output": output,
        "revision": if dir.join(s.artifact).is_file() { Some(if s.id == "build" { build_plan_revision(&dir.join("plan.md"))? } else { artifact_revision(&dir.join(s.artifact))? }) } else { None },
        "review_revision": if dir.join(s.artifact).is_file() { review_revision(root, &id, s, st).ok() } else { None },
        "headings": s.headings().into_iter().chain(added_headings.iter().map(String::as_str)).collect::<Vec<_>>(),
        "agent_extension": agent_extension.as_ref().map(|_| agent_rel),
        "note": st["stages"][cur]["note"], "stale": stale,
        "template": format!("{}{}", s.template.replace("{{title}}", title), template_extension.as_deref().map(|x| format!("\n{x}")).unwrap_or_default()),
        "action": action,
    }))
}

fn log_agent_review(st: &mut Value, action: &str, stage: &str, revision: &str, note: Option<&str>) {
    let mut event = json!({"at": util::now_iso(), "action": action, "stage": stage, "by": "delegated-agent-reviewer", "via": "agent-review", "origin": "workflow" , "revision": revision, "identity_authenticated": false, "independence_authenticated": false});
    if let Some(note) = note { event["note"] = json!(note); }
    if !st["history"].is_array() { st["history"] = json!([]); }
    st["history"].as_array_mut().expect("array").push(event);
}

/// Stable content fingerprint used to bind review evidence to the exact artifact bytes.
/// This is a revision identifier, not a cryptographic integrity or identity guarantee.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("fnv1a64:{:016x}:{}", hash, bytes.len())
}

fn artifact_revision(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read artifact: {e}"))?;
    Ok(fingerprint(&bytes))
}

/// Fingerprint tracked changes (including staged changes) and untracked file contents.
/// Fail closed if Git cannot describe the repository or reports an unresolved merge.
fn build_implementation_revision(root: &Path, id: &str) -> Result<String, String> {
    let run_git = |args: &[&str]| -> Result<Vec<u8>, String> {
        let out = std::process::Command::new("git")
            .arg("-C").arg(root).args(args).output()
            .map_err(|e| format!("cannot inspect repository implementation changes: {e}"))?;
        if !out.status.success() {
            return Err("cannot establish Build implementation revision; a working Git repository is required".into());
        }
        Ok(out.stdout)
    };
    let status = run_git(&["status", "--porcelain=v1", "--untracked-files=all"])?;
    let status_text = String::from_utf8_lossy(&status);
    if status_text.lines().any(|line| line.len() >= 2 && (line.as_bytes()[0] == b'U' || line.as_bytes()[1] == b'U')) {
        return Err("cannot review Build implementation with unresolved Git conflicts".into());
    }
    let diff = run_git(&["diff", "HEAD", "--binary", "--", ".", ":(exclude).dtech-aidlc/**", ":(exclude)target/**"])?;
    let untracked = run_git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    let intent_prefix = format!(".dtech-aidlc/intents/{id}/");
    let unmerged = run_git(&["ls-files", "-u", "-z"])?;
    if !unmerged.is_empty() {
        return Err("cannot review Build implementation with unresolved Git conflicts".into());
    }
    let changed_paths = run_git(&["diff", "HEAD", "--name-only", "-z", "--", ".", ":(exclude).dtech-aidlc/**", ":(exclude)target/**"])?;
    if changed_paths.split(|b| *b == 0).filter(|p| !p.is_empty()).any(|p| String::from_utf8_lossy(p).starts_with(&intent_prefix)) {
        return Err("Build changes include an intent artifact; cannot isolate implementation revision".into());
    }
    let mut evidence = diff;
    for path in untracked.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path_text = String::from_utf8(path.to_vec()).map_err(|_| "untracked path is not valid UTF-8".to_owned())?;
        if path_text.starts_with(".dtech-aidlc/") || path_text.starts_with("target/") { continue; }
        let bytes = std::fs::read(root.join(&path_text)).map_err(|e| format!("cannot read untracked implementation file {path_text}: {e}"))?;
        evidence.extend_from_slice(&(path.len() as u64).to_le_bytes());
        evidence.extend_from_slice(path);
        evidence.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        evidence.extend_from_slice(&bytes);
    }
    let plan = artifact_revision(&intent_dir(root, id).join("plan.md"))?;
    evidence.extend_from_slice(plan.as_bytes());
    Ok(format!("build:{}", fingerprint(&evidence)))
}

fn build_plan_revision(path: &Path) -> Result<String, String> {
    Ok(format!("plan:{}", artifact_revision(path)?))
}

fn build_revision(root: &Path, id: &str) -> Result<String, String> {
    let implementation = build_implementation_revision(root, id)?;
    let plan = build_plan_revision(&intent_dir(root, id).join("plan.md"))?;
    Ok(format!("{}:{}", implementation, plan))
}

fn review_revision(root: &Path, id: &str, stage: &Stage, state: &Value) -> Result<String, String> {
    if stage.id == "build" && state["stages"]["build"]["plan_accepted_revision"].is_string() {
        build_revision(root, id)
    } else if stage.id == "build" {
        build_plan_revision(&intent_dir(root, id).join("plan.md"))
    } else {
        artifact_revision(&intent_dir(root, id).join(stage.artifact))
    }
}

/// Check the current stage's artifact and mark it ready for review.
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
        let template_rel = format!(".dtech-aidlc/templates/{}.md", s.id);
        let extension_text = extension(root, &template_rel)?;
        let extra = match extension_text.as_deref() {
            Some(fragment) => artifact::extension_headings(fragment, &s.headings())?,
            None => Vec::new(),
        };
        let required: Vec<&str> = s
            .headings()
            .into_iter()
            .chain(extra.iter().map(String::as_str))
            .collect();
        let problems = artifact::check(&text, &required);
        if !problems.is_empty() {
            return Err(format!("{rel} is incomplete:\n- {}", problems.join("\n- ")));
        }
        st["stages"][s.id]["status"] = json!(READY);
        let artifact_revision = artifact_revision(&path)?;
        st["stages"][s.id]["artifact_revision"] = json!(artifact_revision);
        let revision = if s.id == "build" { build_plan_revision(&path)? } else { artifact_revision };
        st["stages"][s.id]["revision"] = json!(revision);
        // A plan edited after acceptance needs plan-accept again before implementation review.
        if s.id == "build" && st["stages"][s.id]["plan_accepted_revision"] == json!(revision) {
            st["stages"][s.id]["review_revision"] = json!(build_revision(root, &id)?);
        } else {
            if s.id == "build" { st["stages"][s.id]["plan_accepted_revision"] = Value::Null; }
            st["stages"][s.id]["review_revision"] = json!(review_revision(root, &id, s, &st)?);
        }
        if let Some(e) = st["stages"][s.id].as_object_mut() {
            e.remove("stale");
        }
        log(&mut st, via, "report", s.id, None);
        save(root, &mut st)?;
        Ok(json!({
            "id": id, "stage": s.id, "status": READY, "artifact": rel,
            "revision": revision,
            "action": format!("A reviewer checks {rel} at this revision; use agent-review evidence for loop decisions, or the existing human CLI gate."),
        }))
    })
}

/// Human gate: accept the current stage's reported artifact.
pub fn approve(root: &Path, id: &str, stage_id: &str, note: Option<&str>) -> Result<Value, String> {
    approve_via(root, "cli", id, stage_id, note)
}

fn approve_via(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    note: Option<&str>,
) -> Result<Value, String> {
    traced(root, via, "gate.approved", Some(id), Some(stage_id), || {
        let mut st = load(root, id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        let status = status_of(&st, s.id);
        if status != READY {
            return Err(format!(
                "{} is {status}; its artifact must be reported first",
                s.id
            ));
        }
        let mut entry = json!({"status": APPROVED, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
        if let Some(n) = note {
            entry["note"] = json!(n);
        }
        if let Some(p) = st["stages"][s.id].get("policy") {
            entry["policy"] = p.clone();
        }
        st["stages"][s.id] = entry;
        log(&mut st, via, "approve", s.id, note);
        save(root, &mut st)?;
        let next = brief(root, &st)?;
        Ok(
            json!({"id": id, "stage": s.id, "status": APPROVED, "next": next["stage"], "action": next["action"]}),
        )
    })
}

/// Human gate: send a stage back with a note. Every later stage returns to pending too;
/// artifacts stay on disk for the agent to revise.
pub fn reject(root: &Path, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    reject_via(root, "cli", id, stage_id, note)
}

fn reject_via(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    note: &str,
) -> Result<Value, String> {
    send_back(root, via, id, stage_id, note, "reject")
}

/// Human gate: go back to an earlier stage than the open one. Same reset as `reject`.
pub fn back(root: &Path, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    back_via(root, "cli", id, stage_id, note)
}

fn back_via(root: &Path, via: &str, id: &str, stage_id: &str, note: &str) -> Result<Value, String> {
    send_back(root, via, id, stage_id, note, "back")
}

/// The shared reset for `reject` and `back`: the stage gets a note, every later stage goes
/// to pending, and a later stage whose artifact is on disk is marked stale.
fn send_back(
    root: &Path,
    via: &str,
    id: &str,
    stage_id: &str,
    note: &str,
    action: &str,
) -> Result<Value, String> {
    let is_back = action == "back";
    let event = if is_back {
        "gate.back"
    } else {
        "gate.rejected"
    };
    traced(root, via, event, Some(id), Some(stage_id), || {
        let note = note.trim();
        if note.is_empty() {
            return Err(format!("{action} needs a note that says what to change"));
        }
        let mut st = load(root, id)?;
        if current(&st) == CLOSED {
            return Err(format!("{id} is closed"));
        }
        let s = stage(stage_id)?;
        let idx = stages::index(s.id).expect("known stage");
        if idx > position(&st) {
            return Err(format!(
                "{} is not reached yet; {id} is at stage {}",
                s.id,
                current(&st)
            ));
        }
        if is_back && idx == position(&st) {
            return Err(format!(
                "{} is the open stage or not reached; use reject",
                s.id
            ));
        }
        if !is_back && status_of(&st, s.id) == PENDING {
            return Err(format!("{} has nothing to reject yet", s.id));
        }
        let prefix = if is_back { "back" } else { "rejected" };
        st["stages"][s.id] = json!({"status": PENDING, "note": format!("{prefix}: {note}")});
        let dir = intent_dir(root, id);
        let mut reset = Vec::new();
        for later in &STAGES[idx + 1..] {
            if status_of(&st, later.id) != PENDING {
                reset.push(later.id);
            }
            st["stages"][later.id] = if dir.join(later.artifact).is_file() {
                json!({"status": PENDING, "stale": true})
            } else {
                json!({"status": PENDING})
            };
        }
        log(&mut st, via, action, s.id, Some(note));
        save(root, &mut st)?;
        Ok(json!({
            "id": id, "stage": s.id, "status": PENDING, "reset": reset,
            "action": format!("Rerun {} {id}; the agent reads the note and revises {}.", s.command(), s.artifact),
        }))
    })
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
        let mut st = load(root, id)?;
        let s = stage(stage_id)?;
        let cur = current(&st);
        if cur != s.id {
            return Err(format!("{id} is at stage {cur}, not {}", s.id));
        }
        st["stages"][s.id] = json!({"status": SKIPPED, "reason": reason, "by": util::who(), "origin": util::origin(), "at": util::now_iso()});
        log(&mut st, via, "skip", s.id, Some(reason));
        save(root, &mut st)?;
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

fn close_via(root: &Path, via: &str, id: &str, reason: &str) -> Result<Value, String> {
    traced(root, via, "intent.closed", Some(id), None, || {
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
        log(&mut st, via, "close", cur, Some(reason));
        save(root, &mut st)?;
        let next = brief(root, &st)?;
        Ok(json!({"id": id, "stage": CLOSED, "at_stage": cur, "action": next["action"]}))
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
    traced(root, "agent-review", "gate.reviewed", Some(id), Some(stage_id), || {
        let mut st = load(root, id)?;
        if current(&st) != s.id {
            return Err(format!("{} must be the current stage before agent review", s.id));
        }
        if decision != "plan-accept" && effective_policy(root, &st, s.id)?.as_deref() == Some("human") {
            return Err(format!("stage {} needs a human decision (gate policy human); approve or reject it on the board or with dtech-aidlc approve|reject", s.id));
        }
        if decision == "plan-accept" {
            if stage_id != "build" { return Err("plan-accept is only valid for the Build plan".into()); }
            let actual = build_plan_revision(&intent_dir(root, id).join("plan.md"))?;
            if revision.is_empty() || revision != actual {
                return Err("plan review evidence is missing or stale for the current plan.md revision".into());
            }
            if st["stages"]["build"]["revision"] != actual {
                return Err("Build plan revision was not reported or changed after report".into());
            }
            log_agent_review(&mut st, "plan-accept", "build", &actual, None);
            st["stages"]["build"]["plan_accepted_revision"] = json!(actual);
            save(root, &mut st)?;
            return Ok(json!({"id": id, "stage": "build", "status": status_of(&st, "build"), "revision": actual, "action": "Plan accepted for this revision. Run Build pass 2."}));
        }
        if status_of(&st, s.id) != READY {
            return Err(format!("{} must be the current ready stage before agent review", s.id));
        }
        let actual = review_revision(root, id, s, &st)?;
        let expected = if s.id == "build" { &st["stages"][s.id]["review_revision"] } else { &st["stages"][s.id]["revision"] };
        if revision.is_empty() || revision != actual || expected != revision {
            return Err("review evidence is missing or stale for the current artifact revision".into());
        }
        let note = note.unwrap_or("").trim();
        if decision == "reject" && note.is_empty() {
            return Err("a rejected review needs a note".into());
        }
        if decision == "approve" && s.id == "build"
            && st["stages"]["build"]["plan_accepted_revision"] != json!(build_plan_revision(&intent_dir(root, id).join("plan.md"))?) {
            return Err("Build is not complete: accept the current plan.md revision with plan-accept, implement it, and report before approval".into());
        }
        if decision == "approve" {
            let policy = st["stages"][s.id].get("policy").cloned();
            st["stages"][s.id] = json!({
                "status": APPROVED, "by": "delegated-agent-reviewer", "via": "agent-review",
                "revision": actual, "note": note, "at": util::now_iso(),
                "identity_authenticated": false, "independence_authenticated": false
            });
            if let Some(p) = policy {
                st["stages"][s.id]["policy"] = p;
            }
            log_agent_review(&mut st, "approve", s.id, &actual, Some(note));
            let next = brief(root, &st)?;
            save(root, &mut st)?;
            Ok(json!({"id": id, "stage": s.id, "status": APPROVED, "revision": actual, "next": next["stage"], "action": next["action"]}))
        } else {
            let idx = stages::index(s.id).expect("known stage");
            st["stages"][s.id] = json!({"status": PENDING, "note": format!("rejected: {note}"), "review_revision": actual});
            let dir = intent_dir(root, id);
            let mut reset = Vec::new();
            for later in &STAGES[idx + 1..] {
                if status_of(&st, later.id) != PENDING { reset.push(later.id); }
                st["stages"][later.id] = if dir.join(later.artifact).is_file() { json!({"status": PENDING, "stale": true}) } else { json!({"status": PENDING}) };
            }
            log_agent_review(&mut st, "reject", s.id, &actual, Some(note));
            save(root, &mut st)?;
            Ok(json!({"id": id, "stage": s.id, "status": PENDING, "reset": reset, "revision": actual, "action": format!("Rerun {} {id}; the agent reads the review note and revises {}.", s.command(), s.artifact)}))
        }
    })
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
        "approve" => approve_via(root, "ask", id, need_stage()?, note),
        "reject" => reject_via(root, "ask", id, need_stage()?, text),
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
            let mut st = load(root, id)?;
            let cur = current(&st);
            if cur != "build" {
                return Err(format!(
                    "plan-accept needs the build stage; {id} is at stage {cur}"
                ));
            }
            let path = intent_dir(root, id).join("plan.md");
            if !path.is_file() {
                return Err(format!(
                    "{} does not exist; write it first",
                    util::rel(root, &path)
                ));
            }
            log(&mut st, "ask", "plan-accept", "build", None);
            save(root, &mut st)?;
            Ok(json!({
                "id": id, "stage": "build", "status": status_of(&st, "build"),
                "action": "Plan accepted. Run pass 2: the builder implements plan.md.",
            }))
        },
    )
}

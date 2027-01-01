//! Hub and machine settings from the terminal (P3b R9): the same core functions the board's
//! Settings and Extensions pages call, with `Via::Cli`. Each command resolves the hub as
//! `serve` does (`--hub`, else the only registered hub) and returns the value `main` prints.

use crate::Args;
use dtech_aidlc_core::audit::Via;
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{
    config, extension, home, hub, intent, removal, repos, runner, spawn, terminal, util,
};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::PathBuf;

pub const USAGE: &str = "\
dtech-aidlc settings general [--name <n>] [--description <d>] [--hub <name>]
                                         print, or change, the hub's name and description
dtech-aidlc settings workflow [--gates <stage=policy,...>] [--max-parallel <n>] [--stage-timeout <d>] [--auto-compact <auto|n>] [--hub <name>]
                                         print, or change, gate policies and runner limits. --auto-compact is for new
                                         sessions: 100000 to 1000000 tokens; Claude compacts about 33,000 earlier
dtech-aidlc repos add <name> --github <owner/repo> --description <d> [--path <dir>] [--default-branch <b>]
dtech-aidlc repos edit <name> [--github <owner/repo>] [--description <d>] [--path <dir>] [--default-branch <b>]
dtech-aidlc repos delete <name>
dtech-aidlc repos check <name>           ask gh for your access to the repo and store it
dtech-aidlc extensions list              the hub's extensions and their layers
dtech-aidlc extensions show <agent|template> <name>
dtech-aidlc extensions save <agent|template> <name> --revision <r|none> [--dry-run]
                                         the hub layer's content from stdin (empty deletes)
dtech-aidlc intent retry <id>            queue a blocked intent again
dtech-aidlc intent run <id>              queue an intent for the hub runner
dtech-aidlc intent pause <id>            hold a queued, running or waiting intent (a running session stops)
dtech-aidlc intent resume <id>           queue a paused intent again
dtech-aidlc intent answer <id>           answer the session's questions, JSON on stdin:
                                         {\"answers\": {\"<qid>\": {\"choices\": [..], \"text\": \"..\"}}, \"note\": \"..\"};
                                         queues a needs_input or blocked intent again
dtech-aidlc intent commit <id> [--message <m>]
                                         pause the session, commit and push aidlc/<id> in every repo
dtech-aidlc intent pr <id> [--message <m>]
                                         commit, push and open a draft PR per repo (work in progress)
dtech-aidlc intent ship <id> --reason <r> [--message <m>]
                                         commit, push, draft PRs, then close the intent
dtech-aidlc intent remove <id>... [--yes]
                                         show what removing finished intents deletes (their worktrees);
                                         --yes deletes it. The intent, its branches and telemetry stay.
                                         People only: refused inside an agent session
dtech-aidlc intent model <id> <model|default>
                                         the model for the intent's next sessions (opus, sonnet,
                                         haiku, fable, inherit or an id); a running session keeps its own
dtech-aidlc registry                     the registered repos and hubs
dtech-aidlc registry remove <name>       drop a registered folder that no longer exists
dtech-aidlc port                         the saved dtech-aidlc-web port
dtech-aidlc port <n> | port default      save the port (or go back to 7420) for the next start
dtech-aidlc terminal on | off | status   Terminal view of the Assistant: a shell in the browser with your rights on
                                         this machine. Off by default. `on` is for people only: refused inside
                                         an agent session, and not available on Windows";

/// Why a command failed: bad usage (exit 2), a refusal from core (exit 1), or a result that is not
/// complete, to print before exit 1.
#[derive(Debug)]
pub enum Fail {
    Usage(String),
    Refused(String),
    Incomplete(Value),
}

impl From<String> for Fail {
    fn from(e: String) -> Fail {
        Fail::Refused(e)
    }
}

fn usage<T>(msg: &str) -> Result<T, Fail> {
    Err(Fail::Usage(format!(
        "{msg}\nRun `dtech-aidlc help` for usage."
    )))
}

/// The commands this module owns: `settings`, `repos <sub>`, `extensions`, `intent`,
/// `registry`, `port`, `terminal`.
pub fn owns(pos: &[String]) -> bool {
    match pos.first().map(String::as_str) {
        Some("settings" | "extensions" | "intent" | "registry" | "port" | "terminal") => true,
        Some("repos") => pos.len() > 1,
        _ => false,
    }
}

pub fn run(a: &Args) -> Result<Value, Fail> {
    let p: Vec<&str> = a.pos.iter().map(String::as_str).collect();
    match p.as_slice() {
        ["settings", "general"] => general(a),
        ["settings", "workflow"] => workflow(a),
        ["repos", "add", name] => repo_add(a, name),
        ["repos", "edit", name] => repo_edit(a, name),
        ["repos", "delete", name] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            repos::delete_hub(&h, name, Via::Cli).map_err(repo_err)?;
            Ok(repos::list_hub(&h)?)
        }
        ["repos", "check", name] => repo_check(a, name),
        ["extensions", "list"] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            Ok(extension::listing(&extension::hub_sources(&h), Some(&h)))
        }
        ["extensions", "show", kind, name] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            extension::detail(kind, name, Some(&h), &extension::hub_sources(&h))
                .ok_or_else(|| Fail::Refused(format!("no extension {kind} {name}")))
        }
        ["extensions", "save", kind, name] => extension_save(a, kind, name),
        ["intent", verb @ ("retry" | "run" | "pause" | "resume"), id] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            let f = match *verb {
                "retry" => runner::retry,
                "run" => runner::run,
                "pause" => runner::pause,
                _ => runner::resume,
            };
            f(&h, id, util::now_ms())
                .map_err(|(_, code)| Fail::Refused(format!("intent {verb}: {code}")))?;
            Ok(json!({"id": id, "runner": runner::view(&h, id)}))
        }
        ["intent", "answer", id] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| Fail::Usage(format!("cannot read the answers from stdin: {e}")))?;
            let input: Value = serde_json::from_str(&text)
                .map_err(|e| Fail::Usage(format!("the answers on stdin are not JSON: {e}")))?;
            runner::answer(&h, id, &input, util::now_ms()).map_err(|e| Fail::Refused(e.message))
        }
        ["intent", verb @ ("commit" | "pr" | "ship"), id] => ship(a, verb, id),
        ["intent", "remove", ids @ ..] if !ids.is_empty() => intent_remove(a, ids),
        ["intent", "model", id, model] => {
            only(a, &["--hub"])?;
            let h = hub_root(a)?;
            intent::set_model(&h, "cli", id, model).map_err(|e| {
                if e.starts_with("invalid model") {
                    Fail::Usage(e)
                } else {
                    Fail::Refused(e)
                }
            })
        }
        ["registry"] => {
            only(a, &[])?;
            Ok(registry_rows(&home::roots(&home::dir()?)?))
        }
        ["registry", "remove", name] => {
            only(a, &[])?;
            let home = home::dir()?;
            home::remove_missing(&home, name, Via::Cli)
                .map_err(|(_, code)| Fail::Refused(format!("registry remove {name}: {code}")))?;
            Ok(registry_rows(&home::roots(&home)?))
        }
        ["port"] => {
            only(a, &[])?;
            Ok(json!({"port": home::saved_port(&home::dir()?)?}))
        }
        ["port", value] => {
            only(a, &[])?;
            let port = match *value {
                "default" => None,
                v => Some(home::parse_port(v).map_err(Fail::Usage)?),
            };
            home::set_port(&home::dir()?, port, Via::Cli)?;
            Ok(json!({"port_saved": port, "restart_required": true}))
        }
        ["terminal", verb @ ("on" | "off" | "status")] => {
            only(a, &[])?;
            terminal_switch(verb)
        }
        _ => usage(&format!(
            "unknown command or wrong arguments: {}",
            p.join(" ")
        )),
    }
}

/// `intent commit|pr|ship`: the board's work-in-progress actions, with the hub's gh env.
fn ship(a: &Args, verb: &str, id: &str) -> Result<Value, Fail> {
    use dtech_aidlc_core::{github, ship};
    only(a, &["--hub", "--message", "--reason"])?;
    if verb != "ship" && a.flag("--reason").is_some() {
        return usage("--reason is for intent ship");
    }
    let h = hub_root(a)?;
    let env = spawn::utf8_env(std::env::vars_os());
    let tools = spawn::Tools::from_env(&h, &env);
    let gh_env = github::hub_env(&h, &home::dir()?, &env, &Keychain::from_env(&env))?;
    let message = a.flag("--message");
    let r = match verb {
        "commit" => ship::commit_push(&h, id, message, &gh_env),
        "pr" => ship::open_pr(&h, id, message, &tools.gh, &gh_env),
        _ => {
            let reason = a
                .flag("--reason")
                .ok_or_else(|| Fail::Usage("intent ship needs --reason \"why\"".into()))?;
            ship::ship_close(&h, id, reason, message, &tools.gh, &gh_env)
        }
    };
    r.map_err(|e| Fail::Refused(e.message))
}

/// `terminal on|off|status`: the switch after the command, and the choice about permission prompts.
fn terminal_switch(verb: &str) -> Result<Value, Fail> {
    if verb == "on" && agent_session() {
        return Err(Fail::Refused(
            "only a person can turn on Terminal view, and this is an agent session. Run it in a plain terminal.".into(),
        ));
    }
    let home = home::dir()?;
    match verb {
        "on" => terminal::turn_on(&home, Via::Cli)?,
        "off" => terminal::turn_off(&home, Via::Cli)?,
        _ => {}
    }
    let now = terminal::settings(&home)?;
    Ok(json!({
        "terminal": if now.on { "on" } else { "off" },
        "available": terminal::AVAILABLE,
        "skip_permissions": now.skip_permissions,
    }))
}

/// Whether an agent runs this command: a Claude Code session, or one that the hub started.
pub fn agent_session() -> bool {
    ["CLAUDECODE", "DTECH_AIDLC_INTENT"]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
}

/// `intent remove`: the plans, or with `--yes` the removals, one entry per intent. One that is
/// refused does not stop the others.
fn intent_remove(a: &Args, ids: &[&str]) -> Result<Value, Fail> {
    // Before anything is read. It cannot be undone, and a project installed by an older version
    // has no deny rule for it.
    if agent_session() {
        return Err(Fail::Refused(
            "only a person can remove intents, and this is an agent session. Run it in a plain terminal, or use Remove on the Monitor page.".into(),
        ));
    }
    only(a, &["--yes", "--hub"])?;
    let h = hub_root(a)?;
    let yes = a.flag("--yes").is_some();
    let mut complete = true;
    let rows: Vec<Value> = ids
        .iter()
        .map(|id| {
            let result = if yes {
                removal::remove(&h, id, Via::Cli)
            } else {
                removal::plan(&h, id)
            };
            complete &= matches!(&result, Ok(v) if !yes || v["removed"] == true);
            result.unwrap_or_else(|e| {
                json!({"id": id, "removed": false, "refused": {"code": e.code, "message": e.message}})
            })
        })
        .collect();
    let out = json!({ "removals": rows });
    if complete {
        Ok(out)
    } else {
        Err(Fail::Incomplete(out))
    }
}

/// The text view of [`intent_remove`].
pub fn render_removals(v: &Value, yes: bool) -> String {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut out: Vec<String> = Vec::new();
    for r in v["removals"].as_array().into_iter().flatten() {
        let id = text(&r["id"]);
        if let Some(why) = r["refused"]["message"].as_str() {
            out.push(format!("{id}: not removed. {why}"));
            continue;
        }
        if yes {
            let done = r["removed"] == true;
            out.push(format!(
                "{id}: {}",
                if done {
                    "removed"
                } else {
                    "not removed completely"
                }
            ));
            let rows = r["repos"].as_array().into_iter().flatten();
            for line in rows.chain([r]).filter_map(|row| row["error"].as_str()) {
                out.push(format!("  {line}"));
            }
            continue;
        }
        out.push(format!(
            "{id}: {} ({})",
            text(&r["title"]),
            text(&r["stage"])
        ));
        if r["unfinished"] == true {
            out.push(
                "  An earlier removal did not finish. What is left of its worktrees will be deleted.".into(),
            );
        }
        let trees = r["worktrees"].as_array().map_or(&[][..], Vec::as_slice);
        if trees.is_empty() && r["unfinished"] == false {
            out.push("  no worktrees".into());
        }
        for t in trees {
            out.push(format!(
                "  deletes the worktree of {}: {}",
                text(&t["repo"]),
                text(&t["path"])
            ));
            let ignored = t["ignored"].as_array().into_iter().flatten();
            out.extend(ignored.map(|p| format!("    git-ignored: {}", text(p))));
            match t["ignored_more"].as_u64() {
                None | Some(0) => {}
                Some(1) => out.push("    and 1 more folder".into()),
                Some(n) => out.push(format!("    and {n} more folders")),
            }
        }
    }
    if !yes {
        out.push(
            "Kept: the intent and its files, its branches and pull requests, its telemetry.".into(),
        );
        out.push("Nothing was deleted. Add --yes to remove.".into());
    }
    out.join("\n")
}

fn only(a: &Args, allowed: &[&str]) -> Result<(), Fail> {
    a.only(allowed).map_err(Fail::Usage)
}

/// The active hub as `serve` resolves it.
fn hub_root(a: &Args) -> Result<PathBuf, Fail> {
    let home = home::dir()?;
    let h = home::active_hub(&home::roots(&home)?, a.flag("--hub"))?;
    h.map(|r| r.path).ok_or_else(|| {
        Fail::Refused(
            "no hub: register one with dtech-aidlc init --hub <dir>, or pick one with --hub <name>"
                .into(),
        )
    })
}

fn field_err((status, field): (u16, String)) -> Fail {
    if field == config::AUTO_COMPACT {
        Fail::Refused(format!("--auto-compact {}", config::AUTO_COMPACT_RULE))
    } else if status == 400 {
        Fail::Refused(format!("invalid {field}"))
    } else {
        Fail::Refused(field)
    }
}

fn repo_err((status, code): (u16, &'static str)) -> Fail {
    match (status, code) {
        (400, "bad_request") => Fail::Usage("invalid repo".into()),
        (400, field) => Fail::Refused(format!("invalid {field}")),
        (_, code) => Fail::Refused(code.into()),
    }
}

fn general(a: &Args) -> Result<Value, Fail> {
    only(a, &["--name", "--description", "--hub"])?;
    let h = hub_root(a)?;
    let cur = hub::general(&h)?;
    if a.flag("--name").is_some() || a.flag("--description").is_some() {
        let name = a
            .flag("--name")
            .or(cur["name"].as_str())
            .unwrap_or_default();
        let description = a
            .flag("--description")
            .or(cur["description"].as_str())
            .unwrap_or_default();
        hub::set_general(&h, name, description, Via::Cli).map_err(field_err)?;
    }
    Ok(hub::general(&h)?)
}

fn workflow(a: &Args) -> Result<Value, Fail> {
    only(
        a,
        &[
            "--gates",
            "--max-parallel",
            "--stage-timeout",
            "--auto-compact",
            "--hub",
        ],
    )?;
    let h = hub_root(a)?;
    let mut w = hub::workflow(&h)?;
    let mut changed = false;
    if let Some(pairs) = a.flag("--gates") {
        for pair in pairs.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let Some((stage, policy)) = pair.split_once('=') else {
                return usage(
                    "--gates takes stage=policy pairs, such as design=human,build=delegated",
                );
            };
            w["gates"][stage.trim()] = json!(policy.trim());
        }
        changed = true;
    }
    if let Some(n) = a.flag("--max-parallel") {
        let Ok(n) = n.parse::<u64>() else {
            return usage("--max-parallel needs a whole number");
        };
        w["max_parallel"] = json!(n);
        changed = true;
    }
    if let Some(t) = a.flag("--stage-timeout") {
        w["stage_timeout"] = json!(t);
        changed = true;
    }
    if let Some(t) = a.flag("--auto-compact") {
        // Text that is not a whole number is refused with the range.
        w[config::AUTO_COMPACT] = t.parse::<u64>().map_or_else(|_| json!(t), |n| json!(n));
        changed = true;
    }
    if changed {
        hub::set_workflow(&h, &w, Via::Cli).map_err(field_err)?;
    }
    Ok(hub::workflow(&h)?)
}

/// The repo flags given, as the `repos.json` row keys.
fn repo_flags(a: &Args, row: &mut Map<String, Value>) {
    for (flag, key) in [
        ("--github", "github"),
        ("--description", "description"),
        ("--path", "path"),
        ("--default-branch", "default_branch"),
    ] {
        if let Some(v) = a.flag(flag) {
            row.insert(key.into(), json!(v));
        }
    }
}

const REPO_FLAGS: [&str; 5] = [
    "--github",
    "--description",
    "--path",
    "--default-branch",
    "--hub",
];

fn repo_add(a: &Args, name: &str) -> Result<Value, Fail> {
    only(a, &REPO_FLAGS)?;
    if a.flag("--github").is_none() || a.flag("--description").is_none() {
        return usage("repos add needs --github <owner/repo> and --description <d>");
    }
    let h = hub_root(a)?;
    let mut row = Map::new();
    row.insert("name".into(), json!(name));
    repo_flags(a, &mut row);
    repos::add_hub(&h, &Value::Object(row), Via::Cli).map_err(repo_err)?;
    Ok(repos::list_hub(&h)?)
}

fn repo_edit(a: &Args, name: &str) -> Result<Value, Fail> {
    only(a, &REPO_FLAGS)?;
    let h = hub_root(a)?;
    let list = repos::list_hub(&h)?;
    let cur = list
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["name"] == name)
        .ok_or_else(|| Fail::Refused(format!("no repo {name}")))?;
    let mut row: Map<String, Value> = cur
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| {
            ["name", "github", "path", "default_branch", "description"].contains(&k.as_str())
                && !v.is_null()
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    repo_flags(a, &mut row);
    repos::edit_hub(&h, name, &Value::Object(row), Via::Cli).map_err(repo_err)?;
    Ok(repos::list_hub(&h)?)
}

fn repo_check(a: &Args, name: &str) -> Result<Value, Fail> {
    only(a, &["--hub"])?;
    let h = hub_root(a)?;
    let env = spawn::utf8_env(std::env::vars_os());
    let tools = spawn::Tools::from_env(&h, &env);
    repos::check(
        &h,
        &home::dir()?,
        &env,
        &Keychain::from_env(&env),
        &tools.gh,
        name,
        Via::Cli,
    )
    .map_err(|(status, m)| {
        Fail::Refused(match (status, m.is_empty()) {
            (404, _) => format!("no repo {name}"),
            (_, true) => "settings unavailable".into(),
            _ => m,
        })
    })?;
    Ok(repos::list_hub(&h)?)
}

fn extension_save(a: &Args, kind: &str, name: &str) -> Result<Value, Fail> {
    only(a, &["--revision", "--dry-run", "--hub"])?;
    let revision = match a.flag("--revision") {
        None => return usage("extensions save needs --revision <r> (or none for a new file)"),
        Some("none") => None,
        Some(r) => Some(r),
    };
    let h = hub_root(a)?;
    let mut content = String::new();
    std::io::stdin()
        .take(extension::CONTENT_MAX as u64 + 1)
        .read_to_string(&mut content)
        .map_err(|e| Fail::Usage(format!("cannot read the content from stdin: {e}")))?;
    if content.len() > extension::CONTENT_MAX {
        return usage(&format!(
            "the content is over {} bytes",
            extension::CONTENT_MAX
        ));
    }
    extension::save_hub(
        &h,
        kind,
        name,
        &content,
        revision,
        a.flag("--dry-run").is_some(),
        Via::Cli,
    )
    .map_err(|(_, code, errors)| {
        Fail::Refused(if errors.is_empty() {
            code.to_owned()
        } else {
            format!("{code}: {}", errors.join("; "))
        })
    })
}

/// The registry as the board's Settings shows it.
fn registry_rows(roots: &[home::Root]) -> Value {
    let rows: Vec<Value> = roots
        .iter()
        .map(|r| json!({"name": r.name, "path": r.path.to_string_lossy(), "kind": if r.hub { "hub" } else { "repo" }, "status": home::status(r)}))
        .collect();
    json!({ "roots": rows })
}

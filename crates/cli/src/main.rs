//! `dtech-aidlc` CLI. Runs in the current folder. `--json` prints the raw result.

mod admin;
mod monitor;
mod settings;
mod task_delete;

use dtech_aidlc_core::{
    config, home, hub, install, intent, repos, session_live, session_usage, task, telemetry, util,
};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "dtech-aidlc — the AI-native SDLC loop: plan → design → build → test → deploy → maintain

Setup
  dtech-aidlc install [--harness claude]       agents, slash commands, gate guard, MCP server; creates missing .dtech-aidlc/config.json as {}
  dtech-aidlc config model                     model per agent
  dtech-aidlc config model <agent> <model>     opus | sonnet | haiku | fable | inherit | claude-<id> | default
  dtech-aidlc config reload <agent>            write the agent's model to its installed agent files again
  dtech-aidlc repos                            list .dtech-aidlc/repos.json repository dependencies
  dtech-aidlc init --hub <dir> [--name \"<n>\"]   create a hub (tasks, board, gate policy) and register it

Loop (people and agents)
  dtech-aidlc start \"<idea>\" [--parent <id>]
  dtech-aidlc status [<id>]
  dtech-aidlc next [<id>]                      brief for the current stage
  dtech-aidlc report [<id>] <stage>            check the artifact, mark it ready for review
  dtech-aidlc review <id> <stage> <approve|reject|plan-accept> <revision> [--note \"...\"]
  dtech-aidlc ask <id>                         questions for a person as JSON on stdin; then stop

Tasks (hubs)
  dtech-aidlc task new \"<title>\" [--type feature|story|bug] [--description \"...\"] [--hints a,b]
  dtech-aidlc task list
  dtech-aidlc task show <id>
  dtech-aidlc task done <id>                     mark the task Done (final)
  dtech-aidlc task edit <id> [--title \"...\"] [--type feature|story|bug] [--description \"...\"] [--hints a,b]
  dtech-aidlc task delete <id>                   show what deleting the task does: its open intents are closed and the
                                                 worktrees of all its intents deleted. Deletes nothing itself
  dtech-aidlc task delete <id> --confirm <code> [--discard-unsaved <code>]
                                                 delete it, with the code that was shown; unsaved work needs the
                                                 second code. People only: refused inside an agent session
  dtech-aidlc start \"<idea>\" --task <id> [--hints a,b]   start an intent under a task

Gates (people only)
  dtech-aidlc approve <id> <stage> [--note \"...\"] [--revision <r>]
  dtech-aidlc reject  <id> <stage> --note \"...\" [--revision <r>]
  dtech-aidlc back    <id> <stage> --note \"...\"     go back to an earlier stage
  dtech-aidlc skip    <id> <stage> --reason \"...\"
  dtech-aidlc close   <id> --reason \"...\"           end the intent at any stage

Gates for Claude after a question
  dtech-aidlc decide <id> <approve|reject|back|skip|close|plan-accept> [<stage>] [--note \"...\"]

Hub runner
  dtech-aidlc session <id> [--compact]         context, state and compactions of the intent's running session;
                                               --compact asks its working agents to compact. People only
  dtech-aidlc hub run [--hub <name>]           run the hub's queued intents in this terminal (no web app)

Monitor (text; the dashboard and board are dtech-aidlc-web)
  dtech-aidlc monitor [--repo <name>] [--limit <n>]   intents and the newest events of all registered repos
  dtech-aidlc monitor <id> [--repo <name>]            one intent's timeline

Telemetry
  dtech-aidlc telemetry collect-session [--hook]  session envelope on stdin; --hook is silent
  dtech-aidlc usage <id> [--json]              token usage, sessions, events and errors of one intent

Hub settings (the board's Settings and Extensions, from the terminal)
{SETTINGS}

Settings (machine and hub)
{ADMIN}

Add --json to any command for machine-readable output.";

fn help() -> String {
    let indented = |usage: &str| {
        let lines: Vec<String> = usage.lines().map(|l| format!("  {l}")).collect();
        lines.join("\n")
    };
    HELP.replace("{SETTINGS}", &indented(settings::USAGE))
        .replace("{ADMIN}", &indented(admin::USAGE))
}

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, String)>,
    json: bool,
}

impl Args {
    fn parse(raw: Vec<String>) -> Result<Args, String> {
        let mut a = Args {
            pos: vec![],
            flags: vec![],
            json: false,
        };
        let mut it = raw.into_iter();
        while let Some(x) = it.next() {
            match x.as_str() {
                "--json" => a.json = true,
                "--hook" | "--dry-run" | "--yes" | "--compact" => a.flags.push((x, String::new())),
                "--parent" | "--note" | "--reason" | "--harness" | "--hub" | "--name"
                | "--task" | "--hints" | "--description" | "--revision" | "--repo" | "--limit"
                | "--github" | "--path" | "--default-branch" | "--gates" | "--max-parallel"
                | "--stage-timeout" | "--auto-compact" | "--type" | "--title" | "--confirm"
                | "--discard-unsaved" => {
                    let v = it.next().ok_or(format!("{x} needs a value"))?;
                    a.flags.push((x, v));
                }
                f if f.starts_with("--") => return Err(format!("unknown option {f}")),
                _ => a.pos.push(x),
            }
        }
        Ok(a)
    }

    fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Fails on options this command does not take.
    fn only(&self, allowed: &[&str]) -> Result<(), String> {
        match self
            .flags
            .iter()
            .find(|(k, _)| !allowed.contains(&k.as_str()))
        {
            Some((k, _)) => Err(format!("{k} does not apply to this command")),
            None => Ok(()),
        }
    }
}

fn usage(msg: &str) -> Result<Value, String> {
    Err(format!("{msg}\nRun `dtech-aidlc help` for usage."))
}

/// The registered hub that contains `root`.
fn need_hub(root: &Path) -> Result<PathBuf, String> {
    hub::find(&home::dir()?, root).ok_or_else(|| {
        "not a hub: run dtech-aidlc init --hub <dir>, then run this inside it".into()
    })
}

/// On success in a hub with no repos, the empty-hub warning on stderr; `r` is returned as is.
fn warn_empty(root: &Path, r: Result<Value, String>) -> Result<Value, String> {
    if let (true, Some(w)) = (r.is_ok(), repos::empty_hub_warning(root)) {
        eprintln!("dtech-aidlc: warning: {w}");
    }
    r
}

/// `a, b` → `["a", "b"]`; empty items are dropped.
fn hints(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Text output of `approve`/`reject` stays 2.14.0's; `--json` keeps the new `revision` key.
fn text_drops_revision(a: &Args, mut v: Value) -> Value {
    if !a.json {
        if let Some(o) = v.as_object_mut() {
            o.remove("revision");
        }
    }
    v
}

/// The folder commands run on: `.` (Mode 1, unchanged), or `DTECH_AIDLC_ROOT` when set, which
/// must be a registered hub (runner sessions work in worktrees outside the hub).
fn cli_root() -> Result<PathBuf, String> {
    let Some(v) = std::env::var_os("DTECH_AIDLC_ROOT").filter(|v| !v.is_empty()) else {
        return Ok(PathBuf::from("."));
    };
    let shown = PathBuf::from(&v);
    let err = || {
        format!(
            "DTECH_AIDLC_ROOT {} is not a registered hub",
            shown.display()
        )
    };
    let p = shown.canonicalize().map_err(|_| err())?;
    match hub::find(&home::dir()?, &p) {
        Some(h) if h == p => Ok(p),
        _ => Err(err()),
    }
}

fn run(a: &Args) -> Result<Value, String> {
    let root = cli_root()?;
    let p: Vec<&str> = a.pos.iter().map(String::as_str).collect();
    match p.as_slice() {
        ["install"] => {
            a.only(&["--harness"])?;
            // Resolve and validate the home first, so a failure leaves the repo untouched.
            let home = home::dir()?;
            home::roots(&home)?;
            let mut out = install::install(&root, a.flag("--harness").unwrap_or("claude"))?;
            let r = home::register(&home, &root, false)?;
            out["registry"] = serde_json::json!({"name": r.name, "path": r.path});
            Ok(out)
        }
        ["init"] => {
            a.only(&["--hub", "--name"])?;
            let dir = a.flag("--hub").ok_or("init needs --hub <dir>")?;
            // An invalid registry fails before any write.
            let home = home::dir()?;
            home::roots(&home)?;
            hub::init(&home, std::path::Path::new(dir), a.flag("--name"))
        }
        ["repos"] => match home::dir().ok().and_then(|h| hub::find(&h, &root)) {
            Some(h) => repos::list_hub(&h),
            None => repos::list(&root),
        },
        ["config", "model"] => match home::dir().ok().and_then(|h| hub::find(&h, &root)) {
            Some(h) => dtech_aidlc_core::ai::agents_view(&h),
            None => config::list(&root),
        },
        ["config", "model", agent, model] => {
            config::set(&root, agent, model, dtech_aidlc_core::audit::Via::Cli)
        }
        ["config", "reload", agent] => {
            let (model, source) = config::model_for(&root, agent)?;
            let model = if source == "default" {
                "default".to_owned()
            } else {
                model
            };
            config::set(&root, agent, &model, dtech_aidlc_core::audit::Via::Cli)
        }
        ["start", title @ ..] if !title.is_empty() => match a.flag("--task") {
            Some(t) => {
                a.only(&["--task", "--hints"])?;
                let hub = need_hub(&root)?;
                warn_empty(
                    &hub,
                    task::add_intent(
                        &hub,
                        "cli",
                        t,
                        &title.join(" "),
                        a.flag("--hints").map(hints),
                    )
                    .map_err(|(_, m)| m),
                )
            }
            None if a.flag("--hints").is_some() => Err("--hints needs --task".into()),
            None => {
                a.only(&["--parent"])?;
                warn_empty(
                    &root,
                    intent::start(&root, "cli", &title.join(" "), a.flag("--parent")),
                )
            }
        },
        ["task", "new", title @ ..] if !title.is_empty() => {
            a.only(&["--description", "--type", "--hints"])?;
            let kind = a
                .flag("--type")
                .map_or(Ok(task::TaskType::default()), task::TaskType::parse)
                .map_err(|(_, m)| m)?;
            let hub = need_hub(&root)?;
            let h = a.flag("--hints").map(hints).unwrap_or_default();
            warn_empty(
                &hub,
                task::new(
                    &hub,
                    &title.join(" "),
                    a.flag("--description").unwrap_or(""),
                    kind,
                    h,
                )
                .map_err(|(_, m)| m),
            )
        }
        ["task", "list"] => {
            a.only(&[])?;
            task::list(&need_hub(&root)?).map_err(|(_, m)| m)
        }
        ["task", "show", id] => {
            a.only(&[])?;
            task::show(&need_hub(&root)?, id).map_err(|(_, m)| m)
        }
        ["task", "done", id] => {
            a.only(&[])?;
            task::done(&need_hub(&root)?, id).map_err(|(_, m)| m)
        }
        ["task", "edit", id] => {
            a.only(&["--title", "--description", "--type", "--hints"])?;
            let kind = a
                .flag("--type")
                .map(task::TaskType::parse)
                .transpose()
                .map_err(|(_, m)| m)?;
            let edit = task::Edit {
                title: a.flag("--title").map(str::to_owned),
                description: a.flag("--description").map(str::to_owned),
                kind,
                hints: a.flag("--hints").map(hints),
            };
            if edit.title.is_none()
                && edit.description.is_none()
                && edit.kind.is_none()
                && edit.hints.is_none()
            {
                return usage("task edit needs --title, --description, --type or --hints");
            }
            task::update(&need_hub(&root)?, id, edit).map_err(|(_, m)| m)
        }
        ["status"] => intent::status(&root, None),
        ["status", id] => match home::dir()
            .ok()
            .filter(|h| hub::find(h, &root).is_some_and(|f| Some(f) == root.canonicalize().ok()))
        {
            Some(home) => hub_status(&home, &root, id),
            None => intent::status(&root, Some(id)),
        },
        ["next"] => intent::next(&root, "cli", None),
        ["next", id] => intent::next(&root, "cli", Some(id)),
        ["ask", id] => {
            a.only(&[])?;
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read the questions from stdin: {e}"))?;
            let input: Value = serde_json::from_str(&text)
                .map_err(|e| format!("the questions on stdin are not JSON: {e}"))?;
            dtech_aidlc_core::ask::ask(&root, "cli", id, &input).map_err(|e| e.message)
        }
        ["report", stage] => intent::report(&root, "cli", None, stage),
        ["report", id, stage] => intent::report(&root, "cli", Some(id), stage),
        ["review", id, stage, decision, revision] => {
            a.only(&["--note"])?;
            intent::agent_review(&root, id, stage, decision, revision, a.flag("--note"))
        }
        ["approve", id, stage] => {
            a.only(&["--note", "--revision"])?;
            let r = intent::gate(
                &root,
                "cli",
                id,
                stage,
                "approve",
                a.flag("--revision"),
                a.flag("--note"),
            );
            Ok(text_drops_revision(a, r?))
        }
        ["reject", id, stage] => {
            a.only(&["--note", "--revision"])?;
            let note = a
                .flag("--note")
                .ok_or("reject needs --note \"what to change\"")?;
            let r = intent::gate(
                &root,
                "cli",
                id,
                stage,
                "reject",
                a.flag("--revision"),
                Some(note),
            );
            Ok(text_drops_revision(a, r?))
        }
        ["back", id, stage] => {
            a.only(&["--note"])?;
            let note = a
                .flag("--note")
                .ok_or("back needs --note \"what to change\"")?;
            intent::back(&root, id, stage, note)
        }
        ["decide", id, action, rest @ ..] if rest.len() <= 1 => {
            a.only(&["--note"])?;
            intent::decide(&root, id, action, rest.first().copied(), a.flag("--note"))
        }
        ["skip", id, stage] => {
            a.only(&["--reason"])?;
            let reason = a.flag("--reason").ok_or("skip needs --reason \"why\"")?;
            intent::skip(&root, id, stage, reason)
        }
        ["close", id] => {
            a.only(&["--reason"])?;
            let reason = a.flag("--reason").ok_or("close needs --reason \"why\"")?;
            intent::close(&root, id, reason)
        }
        ["session", id] => {
            a.only(&["--compact"])?;
            let hub = need_hub(&root)?;
            if a.flag("--compact").is_some() {
                session_live::request_compact(&hub, id, util::now_ms())
                    .map_err(|e| format!("session: {}", e.message))?;
            }
            session_live::view(&hub, id, util::now_ms())
                .map_err(|(_, code)| format!("session: {code}"))
        }
        ["hub", "run"] => {
            a.only(&["--hub"])?;
            hub_run(a.flag("--hub"))
        }
        [] => usage("no command given"),
        [cmd, ..] => usage(&format!("unknown command or wrong arguments: {cmd}")),
    }
}

/// `status <id>` in a hub: the board's intent view with live PR and CI per frozen repo.
fn hub_status(home: &Path, hub: &Path, id: &str) -> Result<Value, String> {
    use dtech_aidlc_core::{github, keychain::Keychain, pr_status, situation, spawn};
    let mut v = intent::detail(hub, id)?;
    let env = spawn::utf8_env(std::env::vars_os());
    let tools = spawn::Tools::from_env(hub, &env);
    let gh_env = github::hub_env(hub, home, &env, &Keychain::from_env(&env));
    pr_status::attach(
        &mut v,
        hub,
        &tools.gh,
        gh_env.as_deref().map_err(String::as_str),
        std::time::Duration::ZERO,
    );
    situation::attach(&mut v);
    Ok(v)
}

/// `hub run`: the hub's queue in this terminal, as the web app runs it, until Ctrl+C.
#[cfg(unix)]
fn hub_run(pick: Option<&str>) -> Result<Value, String> {
    use dtech_aidlc_core::{runner_loop, spawn};
    let home = home::dir()?;
    let h = home::active_hub(&home::roots(&home)?, pick)?
        .ok_or("no hub: register one with dtech-aidlc init --hub <dir>")?;
    let lock = runner_loop::lock(&h.path)?;
    let env = spawn::utf8_env(std::env::vars_os());
    let tools = spawn::Tools::from_env(&h.path, &env);
    eprintln!("hub {} (Ctrl+C to stop)", h.path.display());
    eprintln!("{}", runner_loop::banner(&h.path));
    runner_loop::run_forever(h.path, home, tools, env, lock)
}

#[cfg(not(unix))]
fn hub_run(_: Option<&str>) -> Result<Value, String> {
    Err("hub run is not supported on this platform".into())
}

/// Human-readable output: tables for lists, `key: value` lines otherwise, the action last.
fn render(v: &Value) -> String {
    let mut out = String::new();
    let cell = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    };
    if let Some(rows) = v["intents"].as_array() {
        if rows.is_empty() {
            return "No intents yet. Start one with /dtech-aidlc-plan <idea> or dtech-aidlc start \"<idea>\".".into();
        }
        for r in rows {
            out += &format!(
                "{:<42} {:<9} {:<9} {}\n",
                cell(&r["id"]),
                cell(&r["stage"]),
                cell(&r["status"]),
                cell(&r["title"])
            );
        }
        return out.trim_end().into();
    }
    if let Some(rows) = v.as_array() {
        for r in rows {
            let line: Vec<String> = r
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, x)| format!("{:<22}", cell(x)))
                .collect();
            out += line.join(" ").trim_end();
            out.push('\n');
        }
        return out.trim_end().into();
    }
    let Some(obj) = v.as_object() else {
        return cell(v);
    };
    for (k, x) in obj {
        match (k.as_str(), x) {
            ("action" | "template" | "history", _) | (_, Value::Null) => {}
            ("repos", Value::Array(rows)) => {
                out += "repos:\n";
                for r in rows {
                    let pr = match (&r["pr"], r["pr_error"].as_str()) {
                        (_, Some(e)) => format!("PR status unavailable: {e}"),
                        (Value::Null, None) => "no PR".to_owned(),
                        (p, None) => format!(
                            "PR #{} {} {}  CI {}",
                            cell(&p["number"]),
                            cell(&p["state"]),
                            cell(&p["url"]),
                            cell(&r["ci"])
                        ),
                    };
                    out += &format!("  {}  {}  {pr}\n", cell(&r["name"]), cell(&r["branch"]));
                }
            }
            ("stages", Value::Array(rows)) => {
                out += "stages:\n";
                for r in rows {
                    out += &format!(
                        "  {:<9} {:<9} {:<48} {}\n",
                        cell(&r["stage"]),
                        cell(&r["status"]),
                        cell(&r["artifact"]),
                        cell(&r["note"])
                    );
                }
            }
            ("removal", r) => {
                out += &format!("removed: by {} at {}\n", cell(&r["by"]), cell(&r["at"]));
            }
            (_, Value::Array(items)) => {
                let items: Vec<String> = items.iter().map(cell).collect();
                out += &format!(
                    "{k}: {}\n",
                    if items.is_empty() {
                        "-".into()
                    } else {
                        items.join(", ")
                    }
                );
            }
            _ => out += &format!("{k}: {}\n", cell(x)),
        }
    }
    if let Some(action) = v["action"].as_str() {
        out += &format!("\n→ {action}\n");
    }
    out.trim_end().into()
}

/// Text output of the `task` commands: one row per task, or `key: value` lines for one task.
fn render_task(v: &Value) -> String {
    let s = |x: &Value| {
        x.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| x.to_string())
    };
    if let Some(rows) = v.as_array() {
        if rows.is_empty() {
            return "No tasks yet. Create one with dtech-aidlc task new \"<title>\".".into();
        }
        let line = |r: &Value| {
            let n = r["intents"].as_array().map_or(0, Vec::len);
            // Tasks made before task types have no `type`: `-`.
            let kind = r["type"].as_str().unwrap_or("-");
            format!(
                "{:<8} {:<7} {kind:<8} {}  ({n} intents)",
                s(&r["id"]),
                s(&r["status"]),
                s(&r["title"])
            )
        };
        return rows.iter().map(line).collect::<Vec<_>>().join("\n");
    }
    let Some(obj) = v.as_object() else {
        return s(v);
    };
    let mut out: Vec<String> = vec![];
    for (k, x) in obj {
        let text = match x {
            Value::Array(items) if items.is_empty() => "none".into(),
            Value::String(t) if t.is_empty() => "none".into(),
            Value::Array(items) => items.iter().map(s).collect::<Vec<_>>().join(", "),
            _ => s(x),
        };
        out.push(format!("{k}: {text}"));
    }
    out.join("\n")
}

fn collect_session(raw: Vec<String>) -> ExitCode {
    // Recognize hook intent before parsing, so even malformed options stay silent.
    let hook = raw
        .iter()
        .any(|s| s == "--hook" || s.starts_with("--hook="));
    let result = (|| -> Result<(Value, bool), String> {
        let args = Args::parse(raw).map_err(|_| "invalid collector arguments")?;
        args.only(&["--hook"])
            .map_err(|_| "invalid collector arguments")?;
        if args.pos != ["telemetry", "collect-session"] || (hook && args.json) {
            return Err("invalid collector arguments".into());
        }
        let started = std::time::Instant::now();
        if !telemetry::enabled() {
            return Ok((serde_json::json!({"disabled":true}), args.json));
        }
        let mut bytes = Vec::new();
        std::io::stdin()
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read session envelope")?;
        if bytes.len() > 65536 {
            return Err("session envelope exceeds limit".into());
        }
        let input: Value =
            serde_json::from_slice(&bytes).map_err(|_| "invalid session envelope JSON")?;
        let root = cli_root()?;
        let (snapshot, rows) = session_usage::collect(&root, &input)?;
        if snapshot["disabled"] != true {
            let mut fields = snapshot.as_object().expect("snapshot object").clone();
            fields.insert("via".into(), serde_json::json!("cli"));
            fields.insert("origin".into(), serde_json::json!(util::origin()));
            fields.insert(
                "ms".into(),
                serde_json::json!(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
            );
            fields.insert(
                "outcome".into(),
                serde_json::json!(if snapshot["usage_status"] == "available" {
                    "ok"
                } else {
                    "error"
                }),
            );
            let session = snapshot["session_id"].as_str().unwrap_or_default();
            // Any store error is ignored: the hook never fails.
            if let Ok(home) = home::dir() {
                let _ = dtech_aidlc_core::store::record_session(
                    &home,
                    &root,
                    &telemetry::stamp(fields),
                    session,
                    &rows,
                );
            }
        }
        Ok((snapshot, args.json))
    })();
    if hook {
        return ExitCode::SUCCESS;
    }
    match result {
        Ok((v, true)) => println!("{}", serde_json::to_string_pretty(&v).expect("json")),
        Ok((v, false)) => {
            // Unlike generic workflow rendering, unknown counts must remain visible.
            for (k, x) in v.as_object().expect("snapshot object") {
                println!(
                    "{k}: {}",
                    x.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| x.to_string())
                );
            }
        }
        Err(e) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// `usage <id>`: unlike generic rendering, unknown (`null`) counts print as `unknown`.
fn usage_report(a: &Args) -> ExitCode {
    let result = a.only(&[]).and_then(|_| match a.pos.as_slice() {
        [_, id] => telemetry::usage_report(&PathBuf::from("."), id),
        _ => Err("usage needs one intent id".into()),
    });
    match result {
        Ok(v) if a.json => println!("{}", serde_json::to_string_pretty(&v).expect("json")),
        Ok(v) => {
            let show = |x: &Value| {
                x.as_str().map(str::to_owned).unwrap_or_else(|| {
                    if x.is_null() {
                        "unknown".into()
                    } else {
                        x.to_string()
                    }
                })
            };
            for (k, x) in v.as_object().expect("report object") {
                if k != "sessions" {
                    println!("{k}: {}", show(x));
                }
            }
            for s in v["sessions"].as_array().into_iter().flatten() {
                let toks: Vec<String> = [
                    "input_tokens",
                    "output_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                ]
                .iter()
                .map(|k| format!("{k}={}", show(&s[*k])))
                .collect();
                println!(
                    "session {}: turns={} {}",
                    show(&s["session"]),
                    show(&s["turns"]),
                    toks.join(" ")
                );
            }
        }
        Err(e) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// `monitor [<id>]`: the web Monitor's data as text (`--json`: the raw events and usage).
fn monitor_report(a: &Args) -> ExitCode {
    let result = a.only(&["--repo", "--limit"]).and_then(|_| {
        let id = match a.pos.as_slice() {
            [_] => None,
            [_, id] => Some(id.as_str()),
            _ => return Err("monitor takes at most one intent id".into()),
        };
        let last = match a.flag("--limit") {
            None => 20,
            Some(n) => n
                .parse()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("--limit needs a whole number from 1")?,
        };
        Ok((monitor::data(id, a.flag("--repo"))?, id, last))
    });
    match result {
        Ok((v, _, _)) if a.json => println!("{}", serde_json::to_string_pretty(&v).expect("json")),
        Ok((v, id, last)) => println!("{}", monitor::render(&v, id, last)),
        Err(e) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// A `settings::run` command: pretty JSON with `--json`, else the text view; exit 1 on a
/// refusal, 2 on bad usage.
fn settings_cmd(a: &Args) -> ExitCode {
    let print = |v: &Value| {
        if a.json {
            println!("{}", serde_json::to_string_pretty(v).expect("json"));
        } else if v["removals"].is_array() {
            println!(
                "{}",
                settings::render_removals(v, a.flag("--yes").is_some())
            );
        } else {
            println!("{}", render(v));
        }
    };
    match settings::run(a) {
        Ok(v) => print(&v),
        Err(settings::Fail::Incomplete(v)) => {
            print(&v);
            return ExitCode::FAILURE;
        }
        Err(settings::Fail::Usage(e)) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::from(2);
        }
        Err(settings::Fail::Refused(e)) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw
        .iter()
        .take(2)
        .map(String::as_str)
        .eq(["telemetry", "collect-session"])
    {
        return collect_session(raw);
    }
    if raw.iter().any(|s| s == "--hook") {
        eprintln!("dtech-aidlc: --hook does not apply to this command");
        return ExitCode::from(2);
    }
    match raw.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            println!("{}", help());
            return ExitCode::SUCCESS;
        }
        Some("token" | "github" | "ai") => {
            let args: Vec<&str> = raw.iter().map(String::as_str).collect();
            return match admin::run(&args) {
                Ok(c) => ExitCode::from(c),
                Err(e) => {
                    eprintln!("dtech-aidlc: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("version" | "--version" | "-V") => {
            println!("dtech-aidlc {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let args = match Args::parse(raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("dtech-aidlc: {e}");
            return ExitCode::from(2);
        }
    };
    match args.pos.first().map(String::as_str) {
        Some("usage") => return usage_report(&args),
        Some("monitor") => return monitor_report(&args),
        _ if settings::owns(&args.pos) => return settings_cmd(&args),
        Some("task") if args.pos.get(1).is_some_and(|p| p == "delete") => {
            return task_delete::command(&args, || need_hub(&cli_root()?));
        }
        _ => {}
    }
    match run(&args) {
        Ok(v) if args.json || args.pos == ["repos"] => {
            println!("{}", serde_json::to_string_pretty(&v).expect("json"));
            ExitCode::SUCCESS
        }
        Ok(v) if args.pos.first().map(String::as_str) == Some("task") => {
            println!("{}", render_task(&v));
            ExitCode::SUCCESS
        }
        Ok(v) => {
            println!("{}", render(&v));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("dtech-aidlc: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &[&str]) -> Args {
        Args::parse(raw.iter().map(|s| s.to_string()).collect()).unwrap()
    }

    /// What the Assistant may run through Bash: what reads, and the work of a stage's agents. A
    /// command that changes something only with an argument also needs its rules in `core::spawn`.
    const ALLOWED_TO_THE_ASSISTANT: [&str; 20] = [
        "config model",
        "repos",
        "status",
        "next",
        "report",
        "ask",
        "task list",
        "task show",
        "monitor",
        "telemetry collect-session",
        "usage",
        "settings general",
        "settings workflow",
        "extensions list",
        "extensions show",
        "registry",
        "port",
        "github status",
        "ai status",
        "ai models",
    ];

    /// A new command needs a decision: a deny rule for the Assistant, or a place in the list.
    #[test]
    fn every_command_in_help_is_denied_or_listed_as_allowed() {
        let (home, hub) = (Path::new("/home"), Path::new("/hub"));
        let options = Default::default();
        let settings =
            dtech_aidlc_core::spawn::assistant_settings(home, hub, Value::Null, &options);
        let rules = settings["permissions"]["deny"].as_array().unwrap();
        let denied: Vec<&str> = rules
            .iter()
            .filter_map(|r| {
                r.as_str()?
                    .strip_prefix("Bash(dtech-aidlc ")?
                    .strip_suffix(":*)")
            })
            .collect();
        let help = help();
        // The words before the first placeholder, option or explanation.
        let name = |line: &str| -> Option<String> {
            let command = line.trim_start().strip_prefix("dtech-aidlc ")?;
            let words = command.split(' ');
            let named = words.take_while(|w| w.starts_with(|c: char| c.is_ascii_lowercase()));
            Some(named.collect::<Vec<_>>().join(" ")).filter(|n| !n.is_empty())
        };
        let commands: Vec<String> = help.lines().filter_map(name).collect();

        for command in &commands {
            let is_denied = denied
                .iter()
                .any(|d| format!("{command} ").starts_with(&format!("{d} ")));
            let is_allowed = ALLOWED_TO_THE_ASSISTANT.contains(&command.as_str());
            assert!(is_denied != is_allowed, "{command}");
        }
        for listed in denied.iter().chain(&ALLOWED_TO_THE_ASSISTANT) {
            let is_it = |c: &String| format!("{c} ").starts_with(&format!("{listed} "));
            assert!(commands.iter().any(is_it), "{listed} is no command");
        }
    }

    /// `settings` prints without an option and changes with one, so each option needs its rules.
    #[test]
    fn every_option_of_settings_has_a_deny_rule_for_the_assistant() {
        let (home, hub) = (Path::new("/home"), Path::new("/hub"));
        let settings = dtech_aidlc_core::spawn::assistant_settings(
            home,
            hub,
            Value::Null,
            &Default::default(),
        );
        let rules = settings["permissions"]["deny"].as_array().unwrap();
        let help = help();
        let usage = help
            .lines()
            .filter(|l| l.trim_start().starts_with("dtech-aidlc settings "));
        let options = usage.flat_map(|l| l.split('[').skip(1));
        let options = options.map(|o| o.split(' ').next().unwrap());

        for option in options.filter(|o| *o != "--hub") {
            let rule = format!("Bash(dtech-aidlc settings *{option} *)");
            assert!(rules.contains(&rule.clone().into()), "{rule}");
        }
    }

    #[test]
    fn task_new_type_flag_parses() {
        let a = args(&["task", "new", "Crash", "--type", "bug"]);

        assert_eq!(a.flag("--type"), Some("bug"));
        assert_eq!(a.pos, ["task", "new", "Crash"]);
        assert!(Args::parse(vec![
            "task".into(),
            "new".into(),
            "x".into(),
            "--type".into()
        ])
        .is_err());
    }

    #[test]
    fn task_new_unknown_type_fails_before_touching_a_hub() {
        let e = run(&args(&["task", "new", "x", "--type", "epic"])).unwrap_err();

        assert!(e.contains("unknown task type epic"), "{e}");
    }

    #[test]
    fn task_list_text_shows_type_or_dash() {
        let rows = serde_json::json!([
            {"id": "t-0001", "status": "New", "type": "bug", "title": "Crash", "intents": []},
            {"id": "t-0002", "status": "New", "title": "Old", "intents": []}
        ]);

        let text = render_task(&rows);

        assert_eq!(
            text,
            "t-0001   New     bug      Crash  (0 intents)\nt-0002   New     -        Old  (0 intents)"
        );
    }
}

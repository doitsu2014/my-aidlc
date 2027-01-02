//! The Assistant's only tools: a closed list that reads the hub and stores proposals. They take
//! ids and fixed document names, never a path. Known secrets are masked in every result.

use crate::ask::{refuse, Refused};
use crate::keychain::Keychain;
use crate::{
    ai, assistant, github, home, host_stats, intent, mcp_protocol, runner, situation, stages, task,
    util,
};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The most characters of one result.
pub const RESULT_CHARS: usize = 40_000;
/// Enough bytes for the last `RESULT_CHARS` characters of a log.
const TAIL_BYTES: u64 = 4 * RESULT_CHARS as u64;

/// Finds the chat that is open now. `/clear` changes it while the tool server runs.
pub type CurrentChat = Box<dyn Fn() -> Result<String, Refused>>;

/// The hub and the chat the tools work for.
pub struct Ctx {
    pub hub: PathBuf,
    pub home: PathBuf,
    pub chat: CurrentChat,
    pub keychain: Keychain,
}

/// Serves the tools on stdio until the input ends.
pub fn serve<R: BufRead, W: Write>(ctx: &Ctx, input: R, output: W) -> i32 {
    let host = mcp_protocol::ToolHost {
        list: tool_list,
        call,
        on_error: |_, code| eprintln!("assistant-tools: {code}"),
    };
    mcp_protocol::serve(input, output, &host, ctx)
}

pub fn tool_list() -> Value {
    let text = |description: &str| json!({"type": "string", "description": description});
    let intent = || text("Intent id.");
    let task = || text("Task id, such as t-0001.");
    let stage = json!({"type": "string", "enum": stages::STAGES.map(|s| s.id)});
    let hints = json!({"type": "array", "items": {"type": "string"}, "description": "Names of repos of the hub."});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name": name, "description": description, "inputSchema": {"type": "object",
            "properties": properties, "required": required, "additionalProperties": false}})
    };
    json!([
        tool(
            "hub_overview",
            "All tasks and intents of the hub with their state and what waits for a person.",
            json!({}),
            &[]
        ),
        tool(
            "task_get",
            "One task with its description and intents.",
            json!({"task": task()}),
            &["task"]
        ),
        tool(
            "intent_get",
            "One intent: stages, runner state, history and what waits for a person.",
            json!({"intent": intent()}),
            &["intent"]
        ),
        tool(
            "document_read",
            "The document a stage of an intent wrote.",
            json!({"intent": intent(), "stage": stage.clone()}),
            &["intent", "stage"]
        ),
        tool(
            "run_log_read",
            "The end of the newest run log of an intent.",
            json!({"intent": intent()}),
            &["intent"]
        ),
        tool(
            "lessons_read",
            "The lessons the hub keeps from earlier intents.",
            json!({}),
            &[]
        ),
        tool(
            "resources_read",
            "CPU, memory, disk and GPU use of the hub's machine.",
            json!({}),
            &[]
        ),
        tool(
            "propose_action",
            "Propose one change. Nothing happens until a person confirms it in the app. create_task: title, type, description, repo_hints. edit_task: task and the fields to change. start: task, title, repo_hints. run, retry, pause: intent. answer: intent, and answers to the pending questions (read their ids and options with intent_get) and/or a note for the next session. approve: intent and its open, ready stage, optional reason (a deploy is approved on the intent page). reject: intent, stage, reason. go_back: intent, to (an earlier stage), reason.",
            json!({
                "kind": {"type": "string", "enum": assistant::KINDS},
                "task": task(), "intent": intent(), "title": text("Title in one line."),
                "type": {"type": "string", "enum": ["feature", "story", "bug"]},
                "description": text("The task's text in Markdown."), "repo_hints": hints,
                "answers": {"type": "object", "description": "Keyed by question id: {\"choices\": [option texts], \"text\": free text}.",
                    "additionalProperties": {"type": "object", "properties": {
                        "choices": {"type": "array", "items": {"type": "string"}}, "text": {"type": "string"}},
                        "additionalProperties": false}},
                "note": text("A note for the next session."),
                "stage": stage.clone(), "to": stage.clone(),
                "reason": text("Why: required for reject and go_back.")
            }),
            &["kind"]
        ),
        tool(
            "propose_memory",
            "Propose one fact to remember in later chats. A person saves or refuses it.",
            json!({"text": text("At most 500 characters.")}),
            &["text"]
        ),
    ])
}

/// `None` for a name that is not in the list.
pub fn call(ctx: &Ctx, name: &str, args: &Value) -> Option<Result<Value, Value>> {
    let schema = tool_list()
        .as_array()?
        .iter()
        .find(|t| t["name"] == name)?
        .clone();
    // First: without the secrets nothing can be masked, so nothing is answered or stored.
    let secrets = secrets(&ctx.hub, &ctx.home, &ctx.keychain);
    let result = secrets.and_then(|secrets| {
        check_args(&schema["inputSchema"], args)
            .and_then(|()| run(ctx, name, args))
            .map(|v| limited(masked(v, &secrets)))
            .map_err(|e| Refused {
                message: util::mask_secrets(&e.message, &secrets),
                ..e
            })
    });
    Some(result.map_err(|e| json!({"error": e.code, "message": e.message})))
}

/// `propose_action` checks its own fields by kind; the other tools take text only.
fn check_args(schema: &Value, args: &Value) -> Result<(), Refused> {
    let none = serde_json::Map::new();
    let given = match args {
        Value::Null => &none,
        Value::Object(o) => o,
        _ => return Err(bad("the arguments are an object")),
    };
    match given.keys().find(|k| schema["properties"][*k].is_null()) {
        Some(unknown) => Err(bad(format!("unknown argument {unknown}"))),
        None => Ok(()),
    }
}

fn bad(message: impl Into<String>) -> Refused {
    refuse(400, "bad_argument", message)
}

fn run(ctx: &Ctx, name: &str, args: &Value) -> Result<Value, Refused> {
    let hub = ctx.hub.as_path();
    let text = |key: &str| {
        args[key]
            .as_str()
            .ok_or_else(|| bad(format!("{key} is required")))
    };
    let known_intent = || {
        let id = text("intent")?;
        if !runner::exists(hub, id) {
            return Err(refuse(404, "no_intent", "no such intent"));
        }
        Ok(id)
    };
    let of_task = |(status, message): task::Error| refuse(status, "no_task", message);
    let now = util::now_ms();
    match name {
        "hub_overview" => {
            let mut tasks = task::list(hub).map_err(of_task)?;
            for t in tasks.as_array_mut().into_iter().flatten() {
                // `task_get` has it; many long ones would push the rest out of the result.
                t.as_object_mut().map(|t| t.shift_remove("description"));
            }
            let intents = intent::status(hub, None).map_err(failed)?;
            Ok(json!({"tasks": tasks, "intents": intents}))
        }
        "task_get" => task::detail(hub, text("task")?).map_err(of_task),
        "intent_get" => {
            let mut v = intent::detail(hub, known_intent()?).map_err(failed)?;
            v["situation"] = json!(situation::of(&v, situation::Prs::NotRead));
            Ok(v)
        }
        "document_read" => {
            let id = known_intent()?;
            let stage = stages::get(text("stage")?).ok_or_else(|| bad("unknown stage"))?;
            let path = intent::intent_dir(hub, id).join(stage.artifact);
            Ok(json!({"document": stage.artifact, "text": read_end(&path, None)?}))
        }
        "run_log_read" => {
            let id = known_intent()?;
            let run = runner::load(hub, id).map_err(failed)?;
            let path = run.and_then(|r| runner::log_path(&intent::intent_dir(hub, id), &r));
            let path = path.ok_or_else(missing)?;
            Ok(json!({"text": read_end(&path, Some(TAIL_BYTES))?}))
        }
        "lessons_read" => {
            let path = hub.join(".dtech-aidlc").join("lessons.md");
            Ok(json!({"text": read_end(&path, None)?}))
        }
        "resources_read" => Ok(host_stats::read(hub)),
        "propose_action" => assistant::propose(hub, &(ctx.chat)()?, args, now)
            .map(|id| json!({"proposal": id, "state": "waits for a person"})),
        "propose_memory" => assistant::propose_memory(hub, &(ctx.chat)()?, text("text")?, now)
            .map(|id| json!({"memory": id, "state": "waits for a person"})),
        _ => Err(bad("unknown tool")),
    }
}

fn failed(message: String) -> Refused {
    refuse(500, "unavailable", message)
}

fn missing() -> Refused {
    refuse(404, "no_document", "it is not written yet")
}

/// The text of a regular file, or only its last `tail` bytes from the next full line on, so that
/// no secret is cut in two. A link could lead to any file, so it is refused.
fn read_end(path: &Path, tail: Option<u64>) -> Result<String, Refused> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| missing())?;
    if !meta.is_file() {
        return Err(missing());
    }
    let cannot = |e: std::io::Error| failed(format!("cannot read it: {e}"));
    let mut file = std::fs::File::open(path).map_err(cannot)?;
    let start = tail.map_or(0, |n| meta.len().saturating_sub(n));
    file.seek(SeekFrom::Start(start)).map_err(cannot)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(cannot)?;
    let text = String::from_utf8_lossy(&bytes);
    if start == 0 {
        return Ok(text.into_owned());
    }
    Ok(text.split_once('\n').map_or("", |(_, t)| t).to_owned())
}

/// The board token, the key of every AI profile and the hub's GitHub token.
pub fn secrets(hub: &Path, home: &Path, keychain: &Keychain) -> Result<Vec<String>, Refused> {
    let unknown = |_| {
        refuse(
            503,
            "secrets_unavailable",
            "the hub cannot read its secrets, so it cannot mask them",
        )
    };
    let mut all = vec![home::token(home).map_err(unknown)?];
    for profile in ai::load(hub).map_err(unknown)?.profiles {
        all.extend(ai::key(hub, keychain, &profile.name).map_err(unknown)?);
    }
    all.extend(github::token(hub, keychain).map_err(unknown)?);
    Ok(all)
}

fn masked(v: Value, secrets: &[String]) -> Value {
    match v {
        Value::String(s) => Value::String(util::mask_secrets(&s, secrets)),
        Value::Array(a) => a.into_iter().map(|v| masked(v, secrets)).collect(),
        Value::Object(o) => o
            .into_iter()
            .map(|(k, v)| (k, masked(v, secrets)))
            .collect(),
        other => other,
    }
}

/// A long text keeps its end, where a log says what happened; other results keep their start.
fn limited(mut v: Value) -> Value {
    let length = |s: &str| s.chars().count();
    if let Some(text) = v["text"].as_str().map(str::to_owned) {
        let cut = length(&text).saturating_sub(RESULT_CHARS);
        if cut > 0 {
            v["text"] = json!(text.chars().skip(cut).collect::<String>());
            v["cut"] = json!("the start is left out");
        }
        return v;
    }
    let all = v.to_string();
    if length(&all) <= RESULT_CHARS {
        return v;
    }
    let start: String = all.chars().take(RESULT_CHARS).collect();
    json!({"json": start, "cut": "the end is left out"})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::Via;

    const AI_KEY: &str = "sk-test-SECRET-5678";
    const PAT: &str = "github_pat_TEST_SECRET_9877";

    /// A hub with an AI key and a GitHub token, one intent with a run log, and a chat.
    fn fixture(name: &str) -> (Ctx, String) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-tools-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        let (home, hub) = (d.join("home"), d.join("hub"));
        crate::hub::init(&home, &hub, Some("Hub")).unwrap();
        let hub = hub.canonicalize().unwrap();
        home::token_or_create(&home).unwrap();
        let keychain = Keychain::Fake(d.join("keychain"));
        let profile = json!({"kind": "endpoint", "base_url": "https://gw.example",
            "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
        ai::upsert_profile(&hub, "corp", &profile, Via::Cli).unwrap();
        ai::set_key(&hub, &keychain, "corp", AI_KEY, Via::Cli).unwrap();
        github::set_token(&hub, &keychain, PAT, Via::Cli).unwrap();
        task::new(&hub, "Export", "", task::TaskType::Bug, vec![]).unwrap();
        let started = task::add_intent(&hub, "cli", "t-0001", "Work", None).unwrap();
        let id = started["id"].as_str().unwrap().to_owned();
        std::fs::create_dir_all(intent::intent_dir(&hub, &id).join("runs")).unwrap();
        runner::update(&hub, &id, |r| -> Result<_, ()> {
            let mut r = r.unwrap();
            r.log = Some("runs/plan-1.log".into());
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let chat = assistant::new_chat(&hub, "Chat", 1).unwrap();
        let ctx = Ctx {
            hub,
            home,
            chat: Box::new(move || Ok(chat.clone())),
            keychain,
        };
        (ctx, id)
    }

    fn log_file(ctx: &Ctx, id: &str) -> PathBuf {
        intent::intent_dir(&ctx.hub, id).join("runs/plan-1.log")
    }

    fn answer(ctx: &Ctx, name: &str, args: Value) -> Result<Value, Value> {
        call(ctx, name, &args).unwrap()
    }

    /// AC13: exactly the tools of the spec, and every one of them answers.
    #[test]
    fn tool_list_is_the_closed_list_of_the_spec() {
        let (ctx, id) = fixture("list");
        std::fs::write(log_file(&ctx, &id), "Working\n").unwrap();
        std::fs::write(ctx.hub.join(".dtech-aidlc/lessons.md"), "Test first.").unwrap();
        std::fs::write(intent::intent_dir(&ctx.hub, &id).join("intent.md"), "Why").unwrap();
        let calls = [
            ("hub_overview", json!({})),
            ("task_get", json!({"task": "t-0001"})),
            ("intent_get", json!({"intent": id})),
            ("document_read", json!({"intent": id, "stage": "plan"})),
            ("run_log_read", json!({"intent": id})),
            ("lessons_read", json!({})),
            ("resources_read", json!({})),
            ("propose_action", json!({"kind": "pause", "intent": id})),
            ("propose_memory", json!({"text": "Small tasks"})),
        ];
        let list = tool_list();
        let names: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, calls.each_ref().map(|(name, _)| *name));
        for (name, args) in calls {
            let got = answer(&ctx, name, args);
            assert!(got.is_ok(), "{name}: {got:?}");
        }
        for other in ["Bash", "approve", "settings", "resume"] {
            assert!(call(&ctx, other, &json!({})).is_none(), "{other}");
        }
    }

    #[test]
    fn proposal_goes_to_the_chat_that_is_open_at_the_call() {
        let (mut ctx, _) = fixture("current-chat");
        let chats = ["Before", "After"].map(|t| assistant::new_chat(&ctx.hub, t, 1).unwrap());
        for chat in chats {
            let now = chat.clone();
            ctx.chat = Box::new(move || Ok(now.clone()));
            let wanted = json!({"kind": "create_task", "title": chat});

            answer(&ctx, "propose_action", wanted).unwrap();

            let all = assistant::proposals(&ctx.hub, &chat, 1).unwrap();
            assert_eq!(all.as_array().unwrap().len(), 1);
            assert_eq!(all[0]["action"]["title"], chat);
        }
    }

    #[test]
    fn proposal_without_an_open_chat_is_refused() {
        let (mut ctx, _) = fixture("no-chat");
        ctx.chat = Box::new(|| Err(refuse(409, "no_session", "gone")));

        let action = json!({"kind": "create_task", "title": "T"});
        let refused = answer(&ctx, "propose_action", action).unwrap_err();

        assert_eq!(refused["error"], "no_session");
        assert!(answer(&ctx, "hub_overview", json!({})).is_ok());
    }

    /// AC11: a log with the three secrets shows none of them; what was cut off hides none either.
    #[test]
    fn results_never_hold_a_known_secret() {
        let (ctx, id) = fixture("secrets");
        let token = home::token(&ctx.home).unwrap();
        let line = format!("a {token} b {AI_KEY} c {PAT} d\n");
        std::fs::write(log_file(&ctx, &id), line.repeat(4_000)).unwrap();
        let title = format!("Leak {token}");
        task::new(&ctx.hub, &title, PAT, task::TaskType::Bug, vec![]).unwrap();
        for (name, args) in [
            ("run_log_read", json!({"intent": id})),
            ("intent_get", json!({"intent": id})),
            ("hub_overview", json!({})),
            ("task_get", json!({"task": "t-0002"})),
        ] {
            let text = answer(&ctx, name, args).unwrap().to_string();
            assert!(text.chars().count() < RESULT_CHARS * 2, "{name}");
            for secret in [token.as_str(), AI_KEY, PAT] {
                assert!(!text.contains(secret), "{name}");
                assert!(!text.contains(&secret[..12]), "{name}: a part of it");
            }
        }
        let log = answer(&ctx, "run_log_read", json!({"intent": id})).unwrap();
        assert_eq!(log["text"].as_str().unwrap().chars().count(), RESULT_CHARS);
    }

    /// A secret that cannot be read cannot be masked: an error, never the text.
    #[test]
    fn results_are_refused_when_the_secrets_are_unknown() {
        let (ctx, id) = fixture("unknown-secrets");
        std::fs::write(log_file(&ctx, &id), "text").unwrap();
        std::fs::remove_file(ctx.home.join("token")).unwrap();
        let e = answer(&ctx, "run_log_read", json!({"intent": id})).unwrap_err();
        assert_eq!(e["error"], "secrets_unavailable");
    }

    /// AC11: a path, `..`, an unknown document and an unknown argument are refused.
    #[test]
    fn documents_are_read_by_id_and_name_only() {
        let (ctx, id) = fixture("paths");
        for args in [
            json!({"intent": "../x", "stage": "plan"}),
            json!({"intent": "/etc", "stage": "plan"}),
            json!({"intent": id, "stage": "../state.json"}),
            json!({"intent": id, "stage": "state.json"}),
            json!({"intent": id, "stage": "design"}),
            json!({"intent": id, "stage": "plan", "path": "/etc/passwd"}),
            json!({"intent": id}),
            json!([id]),
        ] {
            let got = answer(&ctx, "document_read", args.clone());
            assert!(got.is_err(), "{args}: {got:?}");
        }
        assert!(answer(&ctx, "run_log_read", json!({"intent": id})).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn documents_that_are_links_are_refused() {
        let (ctx, id) = fixture("links");
        let config = ctx.hub.join(".dtech-aidlc/config.json");
        let plan = intent::intent_dir(&ctx.hub, &id).join("intent.md");
        let _ = std::fs::remove_file(&plan);
        std::os::unix::fs::symlink(&config, plan).unwrap();
        let read = answer(
            &ctx,
            "document_read",
            json!({"intent": id, "stage": "plan"}),
        );
        assert_eq!(read.unwrap_err()["error"], "no_document");
    }
}

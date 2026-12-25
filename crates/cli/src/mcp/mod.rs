//! MCP server over stdio. Five tools: `start`, `status`, `next`, `report`, `ask`. The gates
//! (approve, reject, back, skip, close) and `decide` are deliberately absent: they are CLI only.

use dtech_aidlc_core::{intent, mcp_protocol as protocol};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;

pub struct Ctx {
    pub root: PathBuf,
}

pub fn tool_list() -> Value {
    let id = json!({"type": "string", "description": "Intent id. Optional when exactly one intent is open."});
    let stage = json!({"type": "string", "enum": dtech_aidlc_core::stages::STAGES.map(|s| s.id)});
    json!([
        {
            "name": "start",
            "description": "Start a new dtech-aidlc intent at the plan stage. Returns its id.",
            "inputSchema": {"type": "object", "properties": {
                "title": {"type": "string", "description": "The idea, ticket or incident in one line."},
                "parent": {"type": "string", "description": "Parent intent id, when this intent continues an earlier loop."}
            }, "required": ["title"], "additionalProperties": false}
        },
        {
            "name": "status",
            "description": "List intents, or show one intent's stages, artifacts and history.",
            "inputSchema": {"type": "object", "properties": {"id": id}, "additionalProperties": false}
        },
        {
            "name": "next",
            "description": "Brief for the current stage: agent, model, input files, output path, required headings, template and next action.",
            "inputSchema": {"type": "object", "properties": {"id": id}, "additionalProperties": false}
        },
        {
            "name": "report",
            "description": "Check the stage artifact's required sections and mark it ready for human review. Lists any missing or empty section.",
            "inputSchema": {"type": "object", "properties": {"id": id, "stage": stage}, "required": ["stage"], "additionalProperties": false}
        },
        {
            "name": "ask",
            "description": "Ask a person questions when you need a human answer or decision, then stop without reporting. The board shows them as a survey; the answers land in the intent's answers.md.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string", "description": "Intent id."},
                "context": {"type": "string", "description": "What you found and why you need a person."},
                "questions": {"type": "array", "minItems": 1, "maxItems": 8, "items": {"type": "object", "properties": {
                    "id": {"type": "string", "description": "Short id, lowercase with dashes. Defaults to q<n>."},
                    "text": {"type": "string"},
                    "options": {"type": "array", "items": {"type": "string"}, "maxItems": 8},
                    "multi": {"type": "boolean", "description": "Several options may be chosen."},
                    "other": {"type": "boolean", "description": "A free-text answer is allowed (default true)."}
                }, "required": ["text"], "additionalProperties": false}}
            }, "required": ["id", "questions"], "additionalProperties": false}
        }
    ])
}

fn arg<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

pub fn call(ctx: &Ctx, name: &str, args: &Value) -> Option<Result<Value, Value>> {
    let root = &ctx.root;
    let r = (|| match name {
        "start" => {
            let title = arg(args, "title")?.ok_or("title is required")?;
            intent::start(root, "mcp", title, arg(args, "parent")?)
        }
        "status" => intent::status(root, arg(args, "id")?),
        "next" => intent::next(root, "mcp", arg(args, "id")?),
        "report" => {
            let stage = arg(args, "stage")?.ok_or("stage is required")?;
            intent::report(root, "mcp", arg(args, "id")?, stage)
        }
        "ask" => {
            let id = arg(args, "id")?.ok_or("id is required")?;
            let mut input = args.clone();
            if let Some(o) = input.as_object_mut() {
                o.remove("id");
            }
            dtech_aidlc_core::ask::ask(root, "mcp", id, &input).map_err(|e| e.message)
        }
        _ => Err(String::new()),
    })();
    if !matches!(name, "start" | "status" | "next" | "report" | "ask") {
        return None;
    }
    Some(r.map_err(|e| json!({ "error": e })))
}

fn on_error(_: &Ctx, _: &'static str) {}

/// `dtech-aidlc-mcp [--project <dir>]`. Exit 1 with a message on a bad launch.
pub fn run(args: Vec<OsString>) -> u8 {
    let root = match parse(&args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("dtech-aidlc-mcp: {e}");
            return 1;
        }
    };
    let ctx = Ctx { root };
    let host = protocol::ToolHost {
        list: tool_list,
        call,
        on_error,
    };
    protocol::serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        &host,
        &ctx,
    ) as u8
}

fn parse(args: &[OsString]) -> Result<PathBuf, String> {
    let project = match args {
        [] => PathBuf::from("."),
        [flag, dir] if flag == "--project" => PathBuf::from(dir),
        _ => return Err("usage: dtech-aidlc-mcp [--project <dir>]".into()),
    };
    let root = project
        .canonicalize()
        .map_err(|_| format!("project folder not found: {}", project.display()))?;
    if !root.is_dir() {
        return Err(format!("not a folder: {}", root.display()));
    }
    Ok(root)
}

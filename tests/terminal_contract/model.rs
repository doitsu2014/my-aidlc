//! The scripted model. What it answers depends on the last thing that the person said: `DOBASH
//! <command>` runs a command, `DOREAD <file>` opens a file, `DOTOOL <name> <json>`
//! calls any tool, `DOSLOW` is a long text, anything else is repeated.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Model {
    port: u16,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Model {
    pub fn start() -> Model {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::<Mutex<Vec<Value>>>::default();
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || serve(stream, &seen));
            }
        });
        Model { port, requests }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The requests of the conversation, without the side requests, which have no tools.
    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }

    /// Whether the model was asked with exactly `text` from the person.
    pub fn heard(&self, text: &str) -> bool {
        self.requests()
            .iter()
            .any(|r| said(r).iter().any(|s| s == text))
    }
}

/// The texts of the last message of the person.
pub fn said(request: &Value) -> Vec<String> {
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.iter().rev().find(|m| m["role"] == "user");
    last.map(|m| texts(&m["content"])).unwrap_or_default()
}

pub fn texts(content: &Value) -> Vec<String> {
    match content {
        Value::String(text) => vec![text.clone()],
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

fn serve(mut stream: TcpStream, requests: &Mutex<Vec<Value>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let (mut start, mut length) = (String::new(), 0);
    if reader.read_line(&mut start).is_err() {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    if !start.starts_with("POST /v1/messages") || start.contains("count_tokens") {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let has_tools = request["tools"].as_array().is_some_and(|t| !t.is_empty());
    let (block, pieces) = answer(&request, has_tools);
    if has_tools {
        requests.lock().unwrap().push(request.clone());
    }
    let _ = send(&mut stream, &request, block, &pieces);
}

/// The content block and its text in pieces.
fn answer(request: &Value, has_tools: bool) -> (Value, Vec<String>) {
    let text = |pieces: Vec<String>| (json!({"type": "text", "text": ""}), pieces);
    let last = request["messages"]
        .as_array()
        .and_then(|m| m.iter().rev().find(|m| m["role"] == "user").cloned());
    let content = last.map(|m| m["content"].clone()).unwrap_or_default();
    // What the person said after an interrupted tool comes in one message with its result.
    let blocks = content.as_array().cloned().unwrap_or_default();
    let result = blocks.iter().rposition(|b| b["type"] == "tool_result");
    let said = match result {
        Some(n) => texts(&json!(blocks[n..])),
        None => texts(&content),
    };
    let asked = |word: &str| {
        let found = said.iter().rev().find_map(|s| s.strip_prefix(word));
        found.filter(|_| has_tools)
    };
    if let Some(command) = asked("DOBASH ") {
        return tool(
            "Bash",
            &json!({"command": command.trim(), "description": "test"}),
        );
    }
    if let Some((name, input)) = asked("DOTOOL ").and_then(|call| call.split_once(' ')) {
        return tool(name, &serde_json::from_str(input).unwrap());
    }
    if let Some(file) = asked("DOREAD") {
        // Without a name: the one that the hub's note gives.
        let messages = request["messages"].as_array().into_iter().flatten();
        let all: Vec<String> = messages.flat_map(|m| texts(&m["content"])).collect();
        let note = |s: &String| Some(s.split_once("before you answer:\n")?.1.to_owned());
        let noted = all.iter().rev().find_map(note);
        let noted = noted.as_deref().and_then(|files| files.lines().next());
        let file = Some(file.trim()).filter(|f| !f.is_empty()).or(noted);
        return tool("Read", &json!({"file_path": file.unwrap_or("/missing")}));
    }
    if asked("DOASK").is_some() {
        let option = |label: &str| json!({"label": label, "description": label});
        return tool(
            "AskUserQuestion",
            &json!({"questions": [{"question": "Which one?", "header": "Pick",
                "multiSelect": false, "options": [option("Red"), option("Blue")]}]}),
        );
    }
    if asked("DOPLAN").is_some() {
        return tool("ExitPlanMode", &json!({"plan": "# Plan\n\nstep one"}));
    }
    // Claude Code puts words of its own before what a hook says.
    let goes_on = has_tools && said.iter().any(|s| s.contains("GOONSLOWLY"));
    if goes_on || asked("DOSLOW").is_some() {
        return text((0..60).map(|n| format!("slow{n}\n\n")).collect());
    }
    if result.is_some() {
        return text(vec!["TOOL DONE".into()]);
    }
    let echo = said.last().map(|s| s.chars().take(60).collect::<String>());
    text(vec![format!("ECHO {}", echo.unwrap_or_default())])
}

fn tool(name: &str, input: &Value) -> (Value, Vec<String>) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = format!(
        "toolu_{}",
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    (
        json!({"type": "tool_use", "id": id, "name": name, "input": {}}),
        vec![input.to_string()],
    )
}

fn send(
    stream: &mut TcpStream,
    request: &Value,
    block: Value,
    pieces: &[String],
) -> std::io::Result<()> {
    let is_text = block["type"] == "text";
    let usage = json!({"input_tokens": 10, "output_tokens": 1,
        "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0});
    let id = dtech_aidlc_core::util::uuid_v4()?;
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )?;
    let mut event = |e: Value| {
        let name = e["type"].as_str().unwrap_or_default().to_owned();
        stream.write_all(format!("event: {name}\ndata: {e}\n\n").as_bytes())
    };
    event(
        json!({"type": "message_start", "message": {"id": format!("msg_{id}"),
        "type": "message", "role": "assistant", "model": request["model"], "content": [],
        "stop_reason": null, "stop_sequence": null, "usage": usage}}),
    )?;
    event(json!({"type": "content_block_start", "index": 0, "content_block": block}))?;
    for piece in pieces {
        let delta = if is_text {
            json!({"type": "text_delta", "text": piece})
        } else {
            json!({"type": "input_json_delta", "partial_json": piece})
        };
        event(json!({"type": "content_block_delta", "index": 0, "delta": delta}))?;
        if pieces.len() > 1 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    event(json!({"type": "content_block_stop", "index": 0}))?;
    let stop = if is_text { "end_turn" } else { "tool_use" };
    event(json!({"type": "message_delta",
        "delta": {"stop_reason": stop, "stop_sequence": null}, "usage": {"output_tokens": 20}}))?;
    event(json!({"type": "message_stop"}))
}

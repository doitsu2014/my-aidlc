#![cfg(unix)]
//! Contract with the real `claude`: compaction driven by the real `Runner` (AC3, AC7), and images,
//! level and parameters of stage sessions (AC5, AC13, AC16, AC18 of the image intent), against a
//! scripted model on 127.0.0.1. The Assistant's session is in `terminal_contract`. No login and no
//! real key; HOME is a temp folder. The CI jobs `claude-contract` and
//! `docker-upgrade` run them with `CLAUDE_CONTRACT=1`. By hand:
//! `cargo build && cargo test --test claude_contract -- --ignored --nocapture`.
mod common;
mod terminal_contract;

use common::tmp;
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::runner_loop::Runner;
use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::{
    ai, audit, home, hub, images, intent, runner, session_live, task, task_deletion, util,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const STEPS: usize = 14;

/// Who does the scripted steps.
#[derive(Clone, Copy, PartialEq)]
enum Worker {
    Main,
    Foreground,
    /// The main turn ends while it works.
    Background,
}

/// The scripted model: the worker takes `STEPS` steps, one tool call each.
struct Model {
    worker: Worker,
    steps_file: PathBuf,
    /// Steps whose result came back. The program also sends side requests with the same history and
    /// drops their answers, so a step counts only by its `tool_result`. An interrupted step has one
    /// too, but leaves no line in `steps_file`.
    finished: usize,
    /// Responses since the last summary, when there was one.
    since_summary: Option<u64>,
    launched: bool,
    /// Tokens each step adds, before and after a summary.
    growth: (u64, u64),
}

impl Model {
    /// The content block and the input tokens of the answer to `request`.
    fn answer(&mut self, request: &Value) -> (Value, u64) {
        let messages = request["messages"].as_array().cloned().unwrap_or_default();
        let first = messages.first().map(Value::to_string).unwrap_or_default();
        let last = messages.last().map(Value::to_string).unwrap_or_default();
        let subagent = first.contains("SUBWORK");
        let text = |t: &str| json!({"type": "text", "text": t});
        let result = format!(r#""tool_use_id":"{}""#, step_id(self.finished + 1));
        if messages.iter().any(|m| m.to_string().contains(&result)) {
            self.finished += 1;
        }
        if last.contains("detailed summary") {
            self.since_summary = Some(0);
            let who = if subagent { "SUBWORK" } else { "MAIN" };
            return (text(&format!("<summary>{who} goes on</summary>")), 60_000);
        }
        if !subagent && self.worker != Worker::Main {
            if self.launched {
                return (text("main done"), 2_000);
            }
            self.launched = true;
            let input = json!({"description": "work", "prompt": "SUBWORK go",
                "subagent_type": "general-purpose",
                "run_in_background": self.worker == Worker::Background});
            return (
                json!({"type": "tool_use", "name": "Agent", "input": input}),
                2_000,
            );
        }
        // After the summary the context grows past the earlier trigger again.
        let tokens = match &mut self.since_summary {
            None => 50_000 + self.growth.0 * self.finished as u64,
            Some(n) => {
                *n += 1;
                5_000 + self.growth.1 * *n
            }
        };
        if self.finished == STEPS {
            return (text("work done"), tokens);
        }
        let step = self.finished + 1;
        let command = format!("echo {step} >> '{}'; sleep 1", self.steps_file.display());
        let input = json!({"command": command, "description": "step"});
        (
            json!({"type": "tool_use", "id": step_id(step), "name": "Bash", "input": input}),
            tokens,
        )
    }
}

fn step_id(step: usize) -> String {
    format!("toolu_step_{step}")
}

/// Serves the model `answer`: from a request to the content block and the input tokens.
fn serve(answer: impl FnMut(&Value) -> (Value, u64) + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer = Arc::new(Mutex::new(answer));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = Arc::clone(&answer);
            std::thread::spawn(move || reply(stream, &answer));
        }
    });
    port
}

/// One request per connection. A dropped connection is the program's own choice.
fn reply(mut stream: TcpStream, answer: &Mutex<impl FnMut(&Value) -> (Value, u64)>) {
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
    let (mut block, tokens) = (answer.lock().unwrap())(&request);
    let id = util::uuid_v4().unwrap();
    let (delta, stop) = if block["type"] == "text" {
        let text = block["text"].take();
        block["text"] = json!("");
        (json!({"type": "text_delta", "text": text}), "end_turn")
    } else {
        let input = block["input"].take().to_string();
        block["input"] = json!({});
        if block["id"].is_null() {
            block["id"] = json!(format!("toolu_{id}"));
        }
        (
            json!({"type": "input_json_delta", "partial_json": input}),
            "tool_use",
        )
    };
    let usage = json!({"input_tokens": tokens, "output_tokens": 1,
        "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0});
    let events = [
        json!({"type": "message_start", "message": {"id": format!("msg_{id}"), "type": "message",
            "role": "assistant", "model": request["model"], "content": [], "stop_reason": null,
            "stop_sequence": null, "usage": usage}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
            "usage": {"output_tokens": 20}}),
        json!({"type": "message_stop"}),
    ];
    let mut out = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    for e in events {
        out += &format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap());
    }
    let _ = stream.write_all(out.as_bytes());
}

/// The hub passes no endpoint on, so a wrapper sets the scripted one.
fn claude_for(dir: &Path, port: u16) -> PathBuf {
    let claude = dir.join("claude-wrapper");
    let script = format!(
        "#!/bin/sh\nexport ANTHROPIC_BASE_URL=http://127.0.0.1:{port} ANTHROPIC_API_KEY=dummy-key\nexport CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1\nexec claude \"$@\"\n"
    );
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    claude
}

fn view(hub: &Path, id: &str) -> Value {
    session_live::view(hub, id, util::now_ms()).unwrap()
}

/// What a session left behind.
struct Ended {
    view: Value,
    log: String,
    /// The `compact_boundary` rows of all transcripts, each with its file.
    boundaries: Vec<(PathBuf, Value)>,
}

/// Runs a stage whose `worker` takes the scripted steps until its session ends, and checks that
/// every step ran exactly once. `each` sees the hub, the intent and the view of every tick.
fn run_stage(
    worker: Worker,
    growth: (u64, u64),
    threshold: Option<u64>,
    mut each: impl FnMut(&Path, &str, &Value),
) -> Ended {
    let dir = tmp();
    let (hub, home) = (dir.join("hub"), dir.join("home"));
    hub::init(&home, &hub, Some("Hub")).unwrap();
    let hub = hub.canonicalize().unwrap();
    if let Some(tokens) = threshold {
        let mut w = hub::workflow(&hub).unwrap();
        w["auto_compact"] = json!(tokens);
        hub::set_workflow(&hub, &w, dtech_aidlc_core::audit::Via::Cli).unwrap();
    }
    home::token_or_create(&home).unwrap();
    std::fs::write(
        dtech_aidlc_core::repos::path(&hub),
        r#"{"repos":[{"name":"a","github":"acme/a","description":"Repo A"}]}"#,
    )
    .unwrap();
    task::new(&hub, "T", "", task::TaskType::Feature, vec![]).unwrap();
    let id = task::add_intent(&hub, "cli", "t-0001", "Work", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let steps_file = dir.join("steps");
    let mut model = Model {
        worker,
        steps_file: steps_file.clone(),
        finished: 0,
        since_summary: None,
        launched: false,
        growth,
    };
    let port = serve(move |request| model.answer(request));
    let claude = claude_for(&dir, port);
    let cli = PathBuf::from(env!("CARGO_BIN_EXE_dtech-aidlc"));
    let path = format!(
        "{}:{}",
        cli.parent().unwrap().display(),
        std::env::var("PATH").unwrap()
    );
    let env = [
        ("PATH", path),
        ("HOME", dir.join("userhome").display().to_string()),
        ("DTECH_AIDLC_HOME", home.display().to_string()),
        (
            "DTECH_AIDLC_FAKE_KEYCHAIN",
            dir.join("keychain").display().to_string(),
        ),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .to_vec();
    std::fs::create_dir_all(dir.join("userhome")).unwrap();
    let tools = Tools {
        claude,
        gh: dir.join("missing-gh"),
        github_url: "file:///nowhere/".into(),
    };
    let mut r = Runner::new(hub.clone(), home, tools, env);
    let log = || {
        std::fs::read_to_string(intent::intent_dir(&hub, &id).join("runs/plan-1.log"))
            .unwrap_or_default()
    };
    let t = Instant::now();
    loop {
        assert!(
            t.elapsed() < Duration::from_secs(90),
            "{}\n{}",
            view(&hub, &id),
            log()
        );
        r.tick(util::now_ms());
        let v = view(&hub, &id);
        each(&hub, &id, &v);
        if v["session"]["state"] == "ended" {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }

    let steps: Vec<String> = (1..=STEPS).map(|n| n.to_string()).collect();
    let ran = std::fs::read_to_string(steps_file).unwrap();
    assert_eq!(ran.lines().collect::<Vec<_>>(), steps);
    assert!(!log().contains("thrashing"), "{}", log());
    let run = runner::load(&hub, &id).unwrap().unwrap();
    assert_eq!((run.exit, run.spawns), (Some(0), 1), "{run:?}");
    Ended {
        view: view(&hub, &id),
        log: log(),
        boundaries: boundaries(&dir.join("userhome")),
    }
}

/// AC3: a request compacts the worker once, and the override was back at 100, confirmed, while the
/// worker still had steps to go.
fn compacts_once_without_losing_a_step(worker: Worker) {
    let (mut asked, mut agents_when_done) = (false, None);
    let ended = run_stage(worker, (1_000, 10_000), None, |hub, id, v| {
        if !asked {
            asked = session_live::request_compact(hub, id, util::now_ms()).is_ok();
        } else if v["request"]["state"] != "requested" && agents_when_done.is_none() {
            agents_when_done = Some(v["session"]["agents"].as_array().unwrap().len());
        }
    });
    let v = &ended.view;
    println!("{}", v["request"]);
    assert_eq!(v["request"]["state"], "done", "{v}\n{}", ended.log);
    let compacted = v["request"]["compacted"].as_array().unwrap();
    assert_eq!(compacted.len(), 1, "one compaction: {v}");
    assert!(compacted[0]["after"].as_u64() < compacted[0]["before"].as_u64());
    assert!(v["request"]["note"].is_null(), "100 was not confirmed: {v}");
    let still_working = if worker == Worker::Main { 1 } else { 2 };
    assert_eq!(agents_when_done, Some(still_working), "confirmed too late");
    assert_eq!(ended.boundaries.len(), 1, "{:?}", ended.boundaries);
}

/// AC7: with a threshold of 100000 the worker compacts by itself between 60,000 and 80,000 tokens.
fn compacts_by_itself_below_the_threshold(worker: Worker) {
    let ended = run_stage(worker, (3_000, 1_000), Some(100_000), |_, _, _| {});
    let [(file, boundary)] = &ended.boundaries[..] else {
        panic!("one compaction: {:?}", ended.boundaries);
    };
    let before = boundary["compactMetadata"]["preTokens"].as_u64().unwrap();
    println!("compacted by itself at {before} tokens");
    assert!((60_000..=80_000).contains(&before), "{boundary}");
    let in_subagent = file.to_string_lossy().contains("/subagents/");
    assert_eq!(in_subagent, worker != Worker::Main, "{}", file.display());
}

/// The `compact_boundary` rows in every transcript below `home`.
fn boundaries(home: &Path) -> Vec<(PathBuf, Value)> {
    let mut folders = vec![home.join(".claude/projects")];
    let mut found = vec![];
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(folder).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x == "jsonl") {
                let text = std::fs::read_to_string(&path).unwrap();
                let rows = text.lines().filter_map(|l| serde_json::from_str(l).ok());
                let boundaries = rows.filter(|r: &Value| r["subtype"] == "compact_boundary");
                found.extend(boundaries.map(|r| (path.clone(), r)));
            }
        }
    }
    found
}

#[test]
#[ignore = "runs the real claude"]
fn compact_main_session() {
    compacts_once_without_losing_a_step(Worker::Main);
}

#[test]
#[ignore = "runs the real claude"]
fn compact_foreground_subagent() {
    compacts_once_without_losing_a_step(Worker::Foreground);
}

#[test]
#[ignore = "runs the real claude"]
fn compact_background_subagent_after_the_main_turn_ended() {
    compacts_once_without_losing_a_step(Worker::Background);
}

#[test]
#[ignore = "runs the real claude"]
fn threshold_main_session() {
    compacts_by_itself_below_the_threshold(Worker::Main);
}

#[test]
#[ignore = "runs the real claude"]
fn threshold_foreground_subagent() {
    compacts_by_itself_below_the_threshold(Worker::Foreground);
}

/// Every file below `folder` with its bytes.
fn files(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(folder).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}

// ---- Images, level and parameters ----

/// A small picture, and its data as a request holds it.
fn picture() -> (Vec<u8>, String) {
    let png = images::bands_png(&[[200, 0, 0], [0, 200, 0], [0, 0, 200]]);
    let data = util::base64(&png);
    (png, data)
}

/// The text of the result of the tool call `id`, once the request holds it.
fn tool_result(request: &Value, id: &str) -> Option<String> {
    let messages = request["messages"].as_array()?;
    let blocks = messages.iter().filter_map(|m| m["content"].as_array());
    let result = blocks.flatten().find(|b| b["tool_use_id"] == id)?;
    Some(match &result["content"] {
        Value::String(text) => text.clone(),
        content => content
            .as_array()?
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect(),
    })
}

/// A throwaway hub with one intent, whose Plan session can be started.
struct StageHub {
    dir: PathBuf,
    hub: PathBuf,
    id: String,
    env: Vec<(String, String)>,
}

impl StageHub {
    fn new(description: impl FnOnce(&Path) -> String) -> StageHub {
        let dir = tmp();
        // The session's own `dtech-aidlc` must open the database of this test process.
        let (hub, home) = (dir.join("hub"), home::dir().unwrap());
        hub::init(&home, &hub, Some("Hub")).unwrap();
        let hub = hub.canonicalize().unwrap();
        home::token_or_create(&home).unwrap();
        for folder in ["userhome/.claude", "tmp"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let text = description(&hub);
        task::new(&hub, "T", &text, task::TaskType::Feature, vec![]).unwrap();
        let id = task::add_intent(&hub, "cli", "t-0001", "Work", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cli = Path::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
        let path = std::env::var("PATH").unwrap();
        let env = [
            (
                "PATH",
                format!("{}:{path}", cli.parent().unwrap().display()),
            ),
            ("HOME", dir.join("userhome").display().to_string()),
            ("TMPDIR", dir.join("tmp").display().to_string()),
            ("DTECH_AIDLC_HOME", home.display().to_string()),
            (
                "DTECH_AIDLC_FAKE_KEYCHAIN",
                dir.join("keychain").display().to_string(),
            ),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .to_vec();
        StageHub { dir, hub, id, env }
    }

    /// Runs the session to its end with a hub program that just started. Returns its id and every
    /// request it sent.
    fn run(
        &self,
        mut answer: impl FnMut(&Value) -> Value + Send + 'static,
    ) -> (String, Vec<Value>) {
        let requests = Arc::new(Mutex::new(vec![]));
        let seen = Arc::clone(&requests);
        let port = serve(move |request| {
            seen.lock().unwrap().push(request.clone());
            (answer(request), 1_000)
        });
        let tools = Tools {
            claude: claude_for(&self.dir, port),
            gh: self.dir.join("missing-gh"),
            github_url: "file:///nowhere/".into(),
        };
        let home = home::dir().unwrap();
        let mut r = Runner::new(self.hub.clone(), home, tools, self.env.clone());
        let t = Instant::now();
        loop {
            r.tick(util::now_ms());
            let run = runner::load(&self.hub, &self.id).unwrap().unwrap();
            if run.exit.is_some() {
                let session = run.session.expect("the session id is recorded");
                assert_eq!(run.exit, Some(0), "{:?}\n{}", run.reason, self.log());
                let all = requests.lock().unwrap().clone();
                return (session, all);
            }
            assert!(t.elapsed() < Duration::from_secs(90), "{}", self.log());
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn log(&self) -> String {
        let path = intent::intent_dir(&self.hub, &self.id).join("runs/plan-1.log");
        std::fs::read_to_string(path).unwrap_or_default()
    }
}

/// The requests of an agent, without side requests such as a title: those have no tools.
fn agent_requests(all: &[Value]) -> Vec<&Value> {
    let with_tools = |r: &&Value| r["tools"].as_array().is_some_and(|t| !t.is_empty());
    let found: Vec<&Value> = all.iter().filter(with_tools).collect();
    assert!(!found.is_empty(), "no request of an agent");
    found
}

/// AC5, AC13: a subagent opens the image that `next` names. After the task is deleted, nothing of
/// the session is left where Claude Code keeps its files.
#[test]
#[ignore = "runs the real claude"]
fn stage_session_reads_a_task_image() {
    let (png, data) = picture();
    let stage = StageHub::new(|hub| {
        let image = images::store_draft(hub, "bands.png", &png, util::now_ms()).unwrap();
        format!("![bands.png](hub-image:{})", image.id)
    });
    let next = format!("dtech-aidlc next {} --json", stage.id);
    let mut path = None;
    let (session, requests) = stage.run(move |request| {
        let subagent = request["messages"][0].to_string().contains("SUBWORK");
        if let Some(brief) = tool_result(request, "toolu_next") {
            let brief: Value = serde_json::from_str(&brief).unwrap_or_default();
            path = brief["task"]["images"][0]["path"]
                .as_str()
                .map(str::to_owned);
        }
        let done = |id: &str| tool_result(request, id).is_some();
        let text = json!({"type": "text", "text": "Done."});
        let (id, name, input) = if subagent {
            if done("toolu_read") {
                return text;
            }
            ("toolu_read", "Read", json!({ "file_path": path }))
        } else if !done("toolu_next") {
            (
                "toolu_next",
                "Bash",
                json!({"command": next, "description": "brief"}),
            )
        } else if !done("toolu_agent") {
            let input = json!({"description": "work", "prompt": "SUBWORK go",
                "subagent_type": "general-purpose", "run_in_background": false});
            ("toolu_agent", "Agent", input)
        } else {
            return text;
        };
        json!({"type": "tool_use", "id": id, "name": name, "input": input})
    });
    let read = requests
        .iter()
        .find(|r| tool_result(r, "toolu_read").is_some());
    let read = read.unwrap_or_else(|| panic!("nothing was read\n{}", stage.log()));
    assert!(read.to_string().contains(&data), "{}", stage.log());

    let folders = [stage.dir.join("userhome/.claude"), stage.dir.join("tmp")];
    let left = || -> Vec<(PathBuf, Vec<u8>)> {
        let all = folders.iter().flat_map(|f| files(f));
        all.filter(|(p, _)| p.to_string_lossy().contains(&session))
            .collect()
    };
    let before = left();
    for (file, bytes) in &before {
        let shown = file.strip_prefix(&stage.dir).unwrap().display();
        let copy = bytes == &png || String::from_utf8_lossy(bytes).contains(&data);
        println!("left by the session: {shown} (holds the image: {copy})");
    }
    assert!(!before.is_empty(), "the session left no file to delete");

    let plan = task_deletion::plan(&stage.hub, "t-0001").unwrap();
    let confirmed = task_deletion::Confirmed {
        plan: plan["plan"].as_str().unwrap(),
        losses: None,
    };
    let done =
        task_deletion::delete(&stage.hub, "t-0001", audit::Via::Cli, confirmed).expect("deleted");
    assert_eq!(done["deleted"], true, "{done}");
    let after: Vec<PathBuf> = left().into_iter().map(|(p, _)| p).collect();
    assert_eq!(after, Vec::<PathBuf>::new());
    // Also no empty folder.
    for folder in &folders {
        assert_eq!(folders_named(folder, &session), Vec::<PathBuf>::new());
    }
}

/// Every folder below `root` with `name` in its name, also an empty one.
fn folders_named(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    for e in std::fs::read_dir(root).unwrap().flatten() {
        if e.file_type().unwrap().is_dir() {
            if e.file_name().to_string_lossy().contains(name) {
                found.push(e.path());
            }
            found.extend(folders_named(&e.path(), name));
        }
    }
    found
}

/// AC16: the level of the profile beats the person's own settings. Without one, theirs is sent.
#[test]
#[ignore = "runs the real claude"]
fn level_beats_personal_settings() {
    let own = r#"{"env": {"CLAUDE_CODE_EFFORT_LEVEL": "low"}}"#;
    for (profile, sent) in [
        (json!({"kind": "machine"}), "low"),
        (json!({"kind": "machine", "reasoning": "max"}), "max"),
    ] {
        let set = |hub: &Path, dir: &Path| {
            std::fs::write(dir.join("userhome/.claude/settings.json"), own).unwrap();
            ai::upsert_profile(hub, "machine", &profile, audit::Via::Cli).unwrap();
        };
        let stage = StageHub::new(|_| String::new());
        set(&stage.hub, &stage.dir);
        let (_, all) = stage.run(|_| json!({"type": "text", "text": "Done."}));
        for r in agent_requests(&all) {
            println!("profile {profile}: {}", r["output_config"]);
            assert_eq!(r["output_config"]["effort"], sent);
        }
    }
}

/// Runs a session on a DeepSeek profile with `options` and returns the requests of its agent.
fn deepseek_session(options: Value) -> Vec<Value> {
    let stage = StageHub::new(|_| String::new());
    let mut profile = json!({"kind": "endpoint", "auth": "bearer",
        "base_url": "https://api.deepseek.com/anthropic", "default_model": "deepseek-flash",
        "models": {"opus": "deepseek-flash", "sonnet": "deepseek-flash", "haiku": "deepseek-flash"}});
    for (key, value) in options.as_object().unwrap() {
        profile[key] = value.clone();
    }
    let keychain = Keychain::from_env(&stage.env);
    ai::upsert_profile(&stage.hub, "ds", &profile, audit::Via::Cli).unwrap();
    ai::set_key(
        &stage.hub,
        &keychain,
        "ds",
        "sk-dummy-0000",
        audit::Via::Cli,
    )
    .unwrap();
    ai::set_active(&stage.hub, "ds", audit::Via::Cli).unwrap();
    let (_, all) = stage.run(|_| json!({"type": "text", "text": "Done."}));
    agent_requests(&all).into_iter().cloned().collect()
}

/// AC18. The wrapper of the test replaces the address, so nothing reaches DeepSeek.
#[test]
#[ignore = "runs the real claude"]
fn deepseek_thinking_off_and_temperature_are_sent() {
    for r in deepseek_session(json!({"thinking": "off", "temperature": 0.3})) {
        let shown = json!({"model": r["model"], "thinking": r["thinking"],
            "temperature": r["temperature"], "output_config": r["output_config"]});
        println!("{shown}");
        assert_eq!(r["model"], "deepseek-flash");
        assert_eq!(r["thinking"], json!({"type": "disabled"}));
        assert_eq!(r["temperature"], 0.3);
        assert!(r["output_config"]["effort"].is_null(), "{shown}");
    }
}

/// AC18
#[test]
#[ignore = "runs the real claude"]
fn max_output_tokens_is_sent() {
    for r in deepseek_session(json!({"max_output_tokens": 64_000})) {
        println!("max_tokens: {}", r["max_tokens"]);
        assert_eq!(r["max_tokens"], 64_000);
    }
}

/// The bytes of a base64 text.
fn plain(base64: &str) -> Vec<u8> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut count) = (Vec::new(), 0u32, 0);
    for c in base64.bytes().filter(|c| *c != b'=') {
        bits = bits << 6 | DIGITS.iter().position(|d| *d == c).unwrap() as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// CI sets `CLAUDE_CONTRACT=1`. Without `claude`, some of these tests would show nothing, because a
/// model that never runs changes nothing either.
#[test]
#[ignore = "runs the real claude"]
fn claude_of_the_contract_can_be_started() {
    let asked = std::process::Command::new("claude")
        .arg("--version")
        .output();

    match asked {
        Ok(said) if said.status.success() => {
            println!("{}", String::from_utf8_lossy(&said.stdout).trim());
        }
        other if std::env::var("CLAUDE_CONTRACT").is_ok_and(|v| v == "1") => {
            panic!("CLAUDE_CONTRACT=1, and `claude` cannot be started: {other:?}")
        }
        other => eprintln!("`claude` cannot be started: {other:?}"),
    }
}

#[test]
fn contract_without_claude_fails_when_required() {
    let empty = tmp();

    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "claude_of_the_contract_can_be_started",
        ])
        .env("PATH", &empty)
        .env("CLAUDE_CONTRACT", "1")
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    assert!(!run.status.success(), "{said}");
    assert!(
        said.contains("CLAUDE_CONTRACT=1, and `claude` cannot be started"),
        "{said}"
    );
    std::fs::remove_dir_all(empty).unwrap();
}

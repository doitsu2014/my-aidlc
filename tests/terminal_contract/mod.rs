//! Contract with the real `claude` in the hub's terminal: a real hub, a scripted model on
//! 127.0.0.1, and a person who types. No login and no real key.

mod bench;
mod chat_tests;
mod hub_tests;
mod message_tests;
mod model;
mod proposal_tests;

use dtech_aidlc_core::audit::{self, Scope, Via};
use dtech_aidlc_core::{db, home, hub, terminal};
use model::Model;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = "/api/assistant/terminal";
const DOWN: &str = "\u{1b}[B";

/// The program that the hub and everything in its terminal is.
fn web_program() -> PathBuf {
    let program = Path::new(env!("CARGO_BIN_EXE_dtech-aidlc")).with_file_name("dtech-aidlc-web");
    assert!(program.is_file(), "run `cargo build` first");
    program
}

fn wait(what: &str, seconds: u64, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "no {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// The visible text without spaces, because Claude Code moves the cursor instead.
fn visible(shown: &[u8]) -> String {
    let (text, mut plain) = (String::from_utf8_lossy(shown), String::new());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            let kind = chars.next();
            if kind == Some('[') {
                chars.by_ref().find(|c| ('@'..='~').contains(c));
            } else if kind == Some(']') {
                chars.by_ref().find(|c| *c == '\u{7}');
            }
        } else if !c.is_whitespace() {
            plain.push(c);
        }
    }
    plain
}

/// The folders of one test: a hub, its home and the home of a person who uses Claude Code for the
/// first time but has seen its introduction. And the scripted model.
struct Places {
    root: PathBuf,
    /// What the hub has in its environment besides the usual.
    more_env: Vec<(String, String)>,
    model: Model,
}

impl Places {
    fn new() -> Places {
        let root = crate::common::tmp();
        hub::init(&root.join("home"), &root.join("hub"), Some("Hub")).unwrap();
        home::token_or_create(&root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("person/.claude")).unwrap();
        std::fs::write(
            root.join("person/.claude.json"),
            r#"{"hasCompletedOnboarding":true,"theme":"dark"}"#,
        )
        .unwrap();
        let places = Places {
            model: Model::start(),
            more_env: Vec::new(),
            root,
        };
        // The hub passes no endpoint on, as for a person who is logged in.
        places.write_claude(&format!(
            "export ANTHROPIC_BASE_URL={} ANTHROPIC_AUTH_TOKEN=dummy",
            places.model.url()
        ));
        places
    }

    fn write_claude(&self, exports: &str) {
        let script = format!(
            "#!/bin/sh\n{exports}\nexport CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 CLAUDE_CODE_DISABLE_AGENT_VIEW=1\nexec claude \"$@\"\n"
        );
        let path = self.root.join("claude-wrapper");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn hub(&self) -> PathBuf {
        self.root.join("hub").canonicalize().unwrap()
    }

    /// Claude Code's configuration folder.
    fn config(&self) -> PathBuf {
        self.root.join("person/.claude")
    }

    /// Where Claude Code works.
    fn work(&self) -> PathBuf {
        let all = std::fs::read_dir(self.home().join("assistant")).unwrap();
        let mut folders = all.flatten().map(|e| e.path()).filter(|p| p.is_dir());
        folders.next().unwrap()
    }

    /// What Claude Code wrote down about `session`.
    fn transcript(&self, session: &str) -> Vec<Value> {
        let projects = std::fs::read_dir(self.config().join("projects"));
        let file = projects
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join(format!("{session}.jsonl")))
            .find(|f| f.is_file());
        let text = file.map(|f| std::fs::read_to_string(f).unwrap());
        text.unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn env(&self) -> Vec<(String, String)> {
        let show = |p: PathBuf| p.display().to_string();
        [
            ("PATH", std::env::var("PATH").unwrap()),
            ("HOME", show(self.root.join("person"))),
            ("SHELL", "/bin/bash".to_owned()),
            ("LANG", "C.UTF-8".to_owned()),
            ("TMPDIR", show(std::env::temp_dir())),
            ("DTECH_AIDLC_HOME", show(self.home())),
            ("DTECH_AIDLC_CLAUDE", show(self.root.join("claude-wrapper"))),
            ("DTECH_AIDLC_GH", show(self.root.join("missing-gh"))),
            (
                "DTECH_AIDLC_FAKE_KEYCHAIN",
                show(self.root.join("keychain")),
            ),
            // The same files for a release build, as in the Docker image.
            ("DTECH_AIDLC_SECRET_DIR", show(self.root.join("keychain"))),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into_iter()
        .chain(self.more_env.clone())
        .collect()
    }

    /// The processes that have a folder of this test or the session `id` in their arguments.
    fn processes(&self, id: &str) -> Vec<String> {
        let asked = Command::new("ps")
            .args(["-A", "-o", "pid=,stat=,args="])
            .output()
            .unwrap();
        let all = String::from_utf8_lossy(&asked.stdout).into_owned();
        let name = self.root.display().to_string();
        all.lines()
            .filter(|l| {
                (l.contains(&name) || l.contains(id)) && l.split_whitespace().nth(1) != Some("Z")
            })
            .map(str::to_owned)
            .collect()
    }
}

impl Places {
    /// The processes that `pid` started itself.
    fn children_of(&self, pid: &str) -> Vec<String> {
        let asked = Command::new("ps")
            .args(["-A", "-o", "pid=,ppid=,args="])
            .output()
            .unwrap();
        let all = String::from_utf8_lossy(&asked.stdout).into_owned();
        all.lines()
            .filter(|l| l.split_whitespace().nth(1) == Some(pid))
            .map(str::to_owned)
            .collect()
    }

    /// Every process that `root` started, directly or not, and every one with a folder of this
    /// test in its arguments: pid and arguments. Without `root` and without ended ones.
    fn programs_under(&self, root: u32) -> Vec<(u32, String)> {
        let asked = Command::new("ps")
            .args(["-A", "-o", "pid=,ppid=,stat=,args="])
            .output()
            .unwrap();
        let all = String::from_utf8_lossy(&asked.stdout).into_owned();
        let rows: Vec<(u32, u32, bool, String)> = all
            .lines()
            .filter_map(|l| {
                let mut words = l.split_whitespace();
                let pid = words.next()?.parse().ok()?;
                let parent = words.next()?.parse().ok()?;
                let ended = words.next()?.starts_with('Z');
                Some((pid, parent, ended, words.collect::<Vec<_>>().join(" ")))
            })
            .collect();
        let mut under = vec![root];
        let mut at = 0;
        while at < under.len() {
            let parent = under[at];
            let children = rows.iter().filter(|r| r.1 == parent);
            under.extend(children.map(|r| r.0));
            at += 1;
        }
        let name = self.root.display().to_string();
        rows.into_iter()
            .filter(|r| r.0 != root && !r.2 && (under.contains(&r.0) || r.3.contains(&name)))
            .map(|r| (r.0, r.3))
            .collect()
    }

    /// The process of Claude Code itself.
    fn claude_pid(&self, session: &str) -> String {
        let all = self.processes(session);
        let is_claude = |l: &&String| l.contains("--settings") && !l.contains("dtech-aidlc-web");
        let line = all.iter().find(is_claude);
        let line = line.unwrap_or_else(|| panic!("no claude in {all:#?}"));
        line.split_whitespace().next().unwrap().to_owned()
    }
}

impl Drop for Places {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A served hub with Terminal view on and an open terminal.
struct Hub {
    server: Child,
    port: u16,
    shown: Arc<Mutex<Vec<u8>>>,
    places: Places,
}

impl Hub {
    fn new() -> Hub {
        Hub::with(Places::new())
    }

    fn with(places: Places) -> Hub {
        terminal::turn_on(&places.home(), Via::Cli).unwrap();
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut server = Command::new(web_program())
            .args(["--no-run", "--port", &port.to_string(), "--hub", "hub"])
            .current_dir(places.home())
            .env_clear()
            .envs(places.env())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stderr.take().unwrap()).lines();
        let started = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|l| l.contains("http://127.0.0.1:"));
        std::thread::spawn(move || lines.for_each(drop));
        let hub = Hub {
            server,
            port,
            shown: Arc::default(),
            places,
        };
        assert!(started, "the hub did not start");
        hub.open();
        hub
    }

    fn open(&self) {
        self.post("/open", json!({"cols": 120, "rows": 40}));
        let stream = self.connect("GET", &format!("{PAGE}/stream?from=0"), "");
        let shown = Arc::clone(&self.shown);
        shown.lock().unwrap().clear();
        std::thread::spawn(move || {
            let mut is_output = false;
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Some(name) = line.strip_prefix("event: ") {
                    is_output = name == "output";
                } else if let Some(data) = line.strip_prefix("data: ").filter(|_| is_output) {
                    shown.lock().unwrap().extend(crate::plain(data));
                }
            }
        });
    }

    fn connect(&self, method: &str, path: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let at = format!("127.0.0.1:{}", self.port);
        let token = home::token(&self.places.home()).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    fn ask(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        let mut answer = String::new();
        self.connect(method, path, body)
            .read_to_string(&mut answer)
            .unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).unwrap())
    }

    fn post(&self, route: &str, body: Value) -> Value {
        let (status, answer) = self.ask("POST", &format!("{PAGE}{route}"), &body.to_string());
        assert_eq!(status, 200, "{route}: {answer}");
        answer
    }

    fn view(&self) -> Value {
        self.ask("GET", PAGE, "").1
    }

    fn lock_reason(&self) -> Value {
        self.view()["lock"]["reason"].clone()
    }

    fn session(&self) -> String {
        self.view()["session"].as_str().unwrap().to_owned()
    }

    fn type_keys(&self, keys: &str) {
        self.post("/input", json!({ "text": keys }));
    }

    /// As a person does it: Claude Code takes text with its Enter at once for a paste.
    fn type_line(&self, line: &str) {
        self.type_keys(line);
        pause(400);
        self.type_keys("\r");
    }

    fn screen(&self) -> String {
        visible(&self.shown.lock().unwrap())
    }

    fn wait_for_screen(&self, text: &str) {
        let wanted: String = text.split_whitespace().collect();
        let start = Instant::now();
        while !self.screen().contains(&wanted) {
            assert!(
                start.elapsed() < Duration::from_secs(25),
                "no {text} in {}",
                self.screen()
            );
            pause(50);
        }
    }

    /// Starts Claude Code with the button and answers the question about trust.
    fn start(&self) -> String {
        self.start_untrusted();
        self.trust();
        self.wait_live();
        self.session()
    }

    /// Claude Code asks about the folder and waits.
    fn start_untrusted(&self) {
        self.post("/claude", json!({}));
        self.wait_for_screen("trust this folder");
        pause(500);
    }

    fn trust(&self) {
        // The first choice is the safe one.
        if self.screen().contains("❯1.No") || self.screen().contains("❯No") {
            self.type_keys(DOWN);
            pause(300);
        }
        self.type_keys("\r");
    }

    fn reopen(&self, chat: &str) {
        self.post("/claude", json!({ "chat": chat }));
    }

    fn wait_live(&self) {
        let start = Instant::now();
        while self.view()["state"] != "live" {
            assert!(
                start.elapsed() < Duration::from_secs(25),
                "{} {}",
                self.view(),
                self.screen()
            );
            pause(50);
        }
        // The input line of Claude Code comes a moment later.
        pause(700);
    }

    fn exit(&self) {
        self.type_line("/exit");
        wait("end of claude", 10, || self.view()["state"] == "shell");
    }

    fn claude_pid(&self) -> String {
        self.places.claude_pid(&self.session())
    }

    /// The rows of `assistant_sessions`: chat, mode and reason.
    fn rows(&self) -> Vec<(String, String, Option<String>)> {
        let c = db::open(&self.places.home()).unwrap();
        let mut asked = c
            .prepare("SELECT chat, mode, reason FROM assistant_sessions ORDER BY rowid")
            .unwrap();
        let rows = asked.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    }

    fn chats(&self) -> Vec<String> {
        let (_, answer) = self.ask("GET", "/api/assistant", "");
        let chats = answer["chats"].as_array().unwrap();
        chats
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn audit(&self) -> Vec<Value> {
        audit::lines(Scope::Machine(&self.places.home()), terminal::AUDIT_LOG).unwrap()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        // Asks it to stop, so that it ends its terminal.
        let _ = Command::new("kill")
            .arg(self.server.id().to_string())
            .status();
        let start = Instant::now();
        while matches!(self.server.try_wait(), Ok(None)) && start.elapsed().as_secs() < 15 {
            pause(50);
        }
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

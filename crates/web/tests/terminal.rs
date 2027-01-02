//! Terminal view of a served hub: who gets in, what its stream sends, and that nothing is left.
#![cfg(unix)]

use dtech_aidlc_core::audit::{self, Scope, Via};
use dtech_aidlc_core::{home, hub, terminal, util};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = "/api/assistant/terminal";
const SIZE: &str = r#"{"cols":80,"rows":24}"#;

/// Says what it was started with, and answers each line that is typed. It ends with `/exit`, and
/// calls its hook with the JSON after `hook`.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then
  if [ -e '{ROOT}/old' ]; then echo '2.1.351 (Claude Code)'; else echo '2.1.352 (Claude Code)'; fi
  exit
fi
env > '{ROOT}/fake-env'
printf '%s\n' "$@" > '{ROOT}/fake-arguments'
stty -echo
echo $$ > '{ROOT}/fake-ready.new'
mv '{ROOT}/fake-ready.new' '{ROOT}/fake-ready'
while read -r line; do
  case "$line" in
    /exit) exit ;;
    "hook "*) printf '%s' "${line#hook }" | "$DTECH_AIDLC_ASSISTANT_LINK" assistant-hook ;;
  esac
  echo "claude heard $line"
done
"#;

/// A folder name that no other test has.
fn unique() -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{}-{n}", std::process::id(), util::now_ms())
}

/// A served hub with a home of its own.
struct Hub {
    root: PathBuf,
    server: Child,
    port: u16,
    token: String,
    /// What the server printed.
    printed: Arc<Mutex<String>>,
}

impl Hub {
    /// With Terminal view on.
    fn new() -> Hub {
        Hub::with(&[])
    }

    /// Also with these variables, and with [`FAKE_CLAUDE`] as the hub's `claude`.
    fn with(variables: &[(&str, &str)]) -> Hub {
        let root = std::env::temp_dir().join(format!("dtech-term-{}", unique()));
        let home = root.join("home");
        hub::init(&home, &root.join("hub"), Some("Hub")).unwrap();
        terminal::turn_on(&home, Via::Cli).unwrap();
        let token = home::token_or_create(&home).unwrap();
        let claude = root.join("bin/claude");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let script = FAKE_CLAUDE.replace("{ROOT}", &root.display().to_string());
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut server = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc-web"))
            .args(["--no-run", "--port", &port.to_string(), "--hub", "hub"])
            .current_dir(&home)
            .env("HOME", &root)
            .env("SHELL", "/bin/sh")
            .env("DTECH_AIDLC_HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("DTECH_AIDLC_CLAUDE", &claude)
            .env("DTECH_AIDLC_GH", home.join("missing-gh"))
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
            .envs(variables.iter().copied())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stderr.take().unwrap()).lines();
        let started = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|l| l.contains("http://127.0.0.1:"));
        let printed = Arc::<Mutex<String>>::default();
        let to = Arc::clone(&printed);
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                to.lock().unwrap().push_str(&(line + "\n"));
            }
        });
        let hub = Hub {
            root,
            server,
            port,
            token,
            printed,
        };
        assert!(started, "the hub did not start");
        hub
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// Sends the request with `headers`; the connection with the answer.
    fn connect(&self, method: &str, path: &str, headers: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\n{headers}Content-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    fn headers(&self) -> String {
        let at = format!("127.0.0.1:{}", self.port);
        format!(
            "Host: {at}\r\nOrigin: http://{at}\r\nAuthorization: Bearer {}\r\n",
            self.token
        )
    }

    /// The status and the body.
    fn ask_with(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, Value) {
        let mut answer = String::new();
        self.connect(method, path, headers, body)
            .read_to_string(&mut answer)
            .unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).unwrap())
    }

    fn post(&self, route: &str, body: &str) -> Value {
        let path = format!("{PAGE}{route}");
        let (status, answer) = self.ask_with("POST", &path, &self.headers(), body);
        assert_eq!(status, 200, "{route}: {answer}");
        answer
    }

    fn view(&self) -> Value {
        self.ask_with("GET", PAGE, &self.headers(), "").1
    }

    fn type_line(&self, line: &str) {
        let body = json!({"text": format!("{line}\r")}).to_string();
        self.post("/input", &body);
    }

    fn stream(&self, from: u64) -> Stream {
        let path = format!("{PAGE}/stream?from={from}");
        let mut reader = BufReader::new(self.connect("GET", &path, &self.headers(), ""));
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut head).unwrap() > 0, "{head}");
        }
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        Stream {
            head: head.to_lowercase(),
            lines: reader.lines(),
        }
    }

    /// Opens the terminal; the number of its shell.
    fn open(&self) -> u32 {
        self.post("/open", SIZE);
        let file = self.root.join("shell-pid");
        self.type_line(&format!("echo $$ > '{}'", file.display()));
        wait_for("number of the shell", || {
            std::fs::read_to_string(&file).is_ok_and(|t| t.ends_with('\n'))
        });
        let pid = std::fs::read_to_string(&file).unwrap();
        pid.trim().parse().unwrap()
    }

    /// Starts Claude Code with the button; the arguments that it got.
    fn start_claude(&self, body: &str) -> Vec<String> {
        let _ = std::fs::remove_file(self.fake("ready"));
        self.post("/claude", body);
        self.claude_arguments()
    }

    /// Of the Claude Code that starts now.
    fn claude_arguments(&self) -> Vec<String> {
        wait_for("start of claude", || self.fake("ready").exists());
        let text = std::fs::read_to_string(self.fake("arguments")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    /// A file that the fake Claude Code writes.
    fn fake(&self, name: &str) -> PathBuf {
        self.root.join(format!("fake-{name}"))
    }

    fn claude_pid(&self) -> u32 {
        let pid = std::fs::read_to_string(self.fake("ready")).unwrap();
        pid.trim().parse().unwrap()
    }

    /// The value that the fake Claude Code had for the variable `name`.
    fn claude_variable(&self, name: &str) -> Option<String> {
        let env = std::fs::read_to_string(self.fake("env")).unwrap();
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}=")).map(str::to_owned))
    }

    /// Calls the hook as Claude Code does at the start of a session; its id and the lock reason.
    fn hook_session_start(&self) -> (String, Value) {
        let id = self.view()["session"].as_str().unwrap().to_owned();
        let input =
            json!({"hook_event_name": "SessionStart", "source": "startup", "session_id": id});
        self.type_line(&format!("hook {input}"));
        wait_for("row of the session", || self.session_row(&id).is_some());
        (id, self.lock_reason())
    }

    /// The configuration folder and the reason of the end.
    fn session_row(&self, chat: &str) -> Option<(String, Option<String>)> {
        let c = dtech_aidlc_core::db::open(&self.home()).unwrap();
        let sql = "SELECT config, reason FROM assistant_sessions WHERE chat = ?1";
        c.query_row(sql, [chat], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok()
    }

    fn lock_reason(&self) -> Value {
        self.view()["lock"]["reason"].clone()
    }

    fn events(&self) -> Vec<Value> {
        audit::lines(Scope::Machine(&self.home()), terminal::AUDIT_LOG).unwrap()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// An open answer of the stream route.
struct Stream {
    head: String,
    lines: std::io::Lines<BufReader<TcpStream>>,
}

#[derive(Debug, Default, PartialEq)]
struct Event {
    name: String,
    id: Option<u64>,
    data: String,
}

impl Stream {
    /// The next event; none when the stream ended, or sent nothing but comments for 30 seconds.
    fn next(&mut self) -> Option<Event> {
        let mut event = Event::default();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            let line = self.lines.next()?.ok()?;
            if let Some(name) = line.strip_prefix("event: ") {
                event.name = name.into();
            } else if let Some(id) = line.strip_prefix("id: ") {
                event.id = id.parse().ok();
            } else if let Some(data) = line.strip_prefix("data: ") {
                event.data = data.into();
            } else if line.is_empty() && !event.name.is_empty() {
                return Some(event);
            }
        }
        None
    }

    /// The output until it holds `text`, and the position after it.
    fn until(&mut self, text: &str) -> (String, u64) {
        let (mut shown, mut position) = (Vec::new(), 0);
        while let Some(event) = self.next() {
            if event.name == "output" {
                shown.extend(plain(&event.data));
                position = event.id.unwrap();
            }
            if String::from_utf8_lossy(&shown).contains(text) {
                return (String::from_utf8(shown).unwrap(), position);
            }
        }
        panic!("no {text} in {}", String::from_utf8_lossy(&shown));
    }

    /// How long it still sends.
    fn time_to_end(mut self) -> Duration {
        let start = Instant::now();
        while self.next().is_some() {}
        start.elapsed()
    }
}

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

fn wait_for(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn runs(pid: u32) -> bool {
    let asked = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&asked.stdout).trim().to_owned();
    !state.is_empty() && !state.starts_with('Z')
}

fn files_under(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn every_terminal_route_without_token_wrong_token_foreign_origin_or_wrong_host_is_refused() {
    let hub = Hub::new();
    let at = format!("127.0.0.1:{}", hub.port);
    let own = format!("Host: {at}\r\nOrigin: http://{at}\r\n");
    let bearer = format!("Authorization: Bearer {}\r\n", hub.token);
    let refusals = [
        (own.clone(), 401),
        (format!("{own}Authorization: Bearer wrong\r\n"), 401),
        (
            format!("Host: {at}\r\nOrigin: https://invalid.example\r\n{bearer}"),
            403,
        ),
        (
            format!("Host: invalid.example\r\nOrigin: http://{at}\r\n{bearer}"),
            421,
        ),
    ];

    for (method, route, body) in [
        ("GET", "", ""),
        ("PUT", "", r#"{"skip_permissions":true,"accept":true}"#),
        ("POST", "/open", SIZE),
        ("POST", "/close", "{}"),
        ("POST", "/input", r#"{"text":"x"}"#),
        ("POST", "/claude", "{}"),
        ("GET", "/stream?from=0", ""),
    ] {
        for (headers, status) in &refusals {
            let path = format!("{PAGE}{route}");
            let (found, answer) = hub.ask_with(method, &path, headers, body);
            assert_eq!(found, *status, "{method} {route} {headers}: {answer}");
        }
    }

    let view = hub.view();
    assert_eq!(view["state"], "closed");
    assert_eq!(
        (&view["position"], &view["skip_permissions"]),
        (&json!(0), &json!(false))
    );
    assert_eq!(hub.events().len(), 1, "only the line of turning it on");
}

#[test]
fn stream_from_position_repeats_the_same_bytes() {
    let hub = Hub::new();
    hub.open();
    let mut first = hub.stream(0);
    assert!(first.head.contains("content-type: text/event-stream"));
    assert!(first.head.contains("cache-control: no-store"));
    assert!(first.head.contains("x-accel-buffering: no"));
    hub.type_line("echo one-$((20+3))");
    let (before, middle) = first.until("one-23");
    hub.type_line("echo two-$((40+5))");
    let (after, _) = first.until("two-45");

    let (all, _) = hub.stream(0).until("two-45");
    let (rest, _) = hub.stream(middle).until("two-45");

    assert!(all.starts_with(&before));
    assert!(rest.starts_with(&after) || after.starts_with(&rest));
    assert!(all.contains(&rest));
}

#[test]
fn stream_from_an_unknown_position_starts_with_a_reset() {
    let hub = Hub::new();
    hub.open();

    let mut stream = hub.stream(1_000_000_000);

    assert_eq!(stream.next().unwrap().name, "state");
    let reset = stream.next().unwrap();
    assert_eq!((reset.name.as_str(), reset.id), ("reset", Some(0)));
    stream.until("echo");
}

#[test]
fn stream_ends_within_2_seconds_after_token_change() {
    let hub = Hub::new();
    hub.open();
    let mut stream = hub.stream(0);
    stream.until("echo");

    home::rotate_token(&hub.home(), Via::Cli).unwrap();

    assert!(stream.time_to_end() < Duration::from_secs(2));
}

#[test]
fn stream_ends_within_2_seconds_after_turning_off() {
    let hub = Hub::new();
    let shell = hub.open();
    let mut stream = hub.stream(0);
    stream.until("echo");

    // As the command line does it, in another process than the hub.
    terminal::turn_off(&hub.home(), Via::Cli).unwrap();

    assert!(stream.time_to_end() < Duration::from_secs(2));
    wait_for("end of the shell", || !runs(shell));
    assert_eq!(hub.view()["state"], "off");
}

#[test]
fn busy_stream_ends_within_2_seconds_after_turning_off() {
    let hub = Hub::new();
    hub.open();
    let mut stream = hub.stream(0);
    hub.type_line("while :; do echo busy; done");
    stream.until("busy\r\nbusy");

    let (status, view) = {
        let off = r#"{"on":false}"#;
        let ended = std::thread::spawn(move || stream.time_to_end());
        let answer = hub.ask_with("PUT", PAGE, &hub.headers(), off);
        assert!(ended.join().unwrap() < Duration::from_secs(2));
        answer
    };

    assert_eq!((status, &view["state"]), (200, &json!("off")));
}

#[test]
fn fourth_viewer_is_refused() {
    let hub = Hub::new();
    hub.open();
    let viewers = [hub.stream(0), hub.stream(0), hub.stream(0)];
    assert_eq!(hub.view()["viewers"], 3);

    let path = format!("{PAGE}/stream?from=0");
    let (status, answer) = hub.ask_with("GET", &path, &hub.headers(), "");
    assert_eq!(
        (status, &answer["error"]),
        (429, &json!("too_many_viewers"))
    );

    drop(viewers);
    wait_for("free places", || hub.view()["viewers"] == 0);
}

#[test]
fn hub_stopped_ends_the_shell() {
    let mut hub = Hub::new();
    let shell = hub.open();

    let stopped = Command::new("kill")
        .arg(hub.server.id().to_string())
        .status()
        .unwrap();
    assert!(stopped.success());
    hub.server.wait().unwrap();

    assert!(!runs(shell));
    let last = hub.events().pop().unwrap();
    assert_eq!(
        (&last["event"], &last["reason"]),
        (&json!("close"), &json!("hub_stopped"))
    );
}

#[test]
fn hub_killed_ends_the_shell() {
    let mut hub = Hub::new();
    let shell = hub.open();

    hub.server.kill().unwrap();
    hub.server.wait().unwrap();

    wait_for("end of the shell", || !runs(shell));
}

#[test]
fn audit_and_output_hold_no_typed_text() {
    let hub = Hub::new();
    hub.open();
    let mut stream = hub.stream(0);

    hub.type_line("echo typed-secret-$((100+11))");
    stream.until("typed-secret-111");
    hub.post("/close", "{}");

    let events = hub.events();
    let names: Vec<&Value> = events.iter().map(|e| &e["event"]).collect();
    assert_eq!(names, ["on", "open", "close"]);
    assert!(!hub.printed.lock().unwrap().contains("typed-secret"));
    for file in files_under(&hub.home()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let holds = bytes.windows(12).any(|w| w == b"typed-secret");
        assert!(!holds, "{}", file.display());
    }
}

// Claude Code, played by a script

fn program() -> String {
    format!("'{}' claude", env!("CARGO_BIN_EXE_dtech-aidlc-web"))
}

/// Whether `arguments` has `words` one after the other.
fn has(arguments: &[String], words: &[&str]) -> bool {
    arguments.windows(words.len()).any(|w| w == words)
}

fn signal(name: &str, pid: u32) {
    let sent = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

/// The launcher is the parent of Claude Code.
fn parent_of(pid: u32) -> u32 {
    let asked = Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let parent = String::from_utf8_lossy(&asked.stdout).trim().to_owned();
    parent.parse().unwrap()
}

#[test]
fn start_with_a_program_in_the_foreground_answers_terminal_busy() {
    let hub = Hub::new();
    hub.open();
    let mut stream = hub.stream(0);
    hub.type_line("cat");
    hub.type_line("cat-reads");
    stream.until("cat-reads\r\ncat-reads");

    let path = format!("{PAGE}/claude");
    let (status, answer) = hub.ask_with("POST", &path, &hub.headers(), "{}");

    assert_eq!((status, &answer["error"]), (409, &json!("terminal_busy")));
    assert!(!hub.fake("ready").exists());
}

#[test]
fn start_with_unfinished_text_runs_only_the_command() {
    for shell in ["/bin/bash", "/bin/dash", "/bin/zsh"] {
        if !Path::new(shell).exists() {
            eprintln!("{shell} is not installed");
            continue;
        }
        let hub = Hub::with(&[("SHELL", shell)]);
        let made = hub.root.join("made");
        let (touch, unfinished) = (format!("touch '{}'", made.display()), "echo 'a\r");
        for text in [format!("{touch} "), format!("{unfinished}{touch}")] {
            hub.open();
            hub.post("/input", &json!({ "text": text }).to_string());

            hub.start_claude("{}");

            assert_eq!(hub.view()["state"], "starting", "{shell}");
            assert!(!made.exists(), "{shell}");
            hub.post("/close", "{}");
        }
    }
}

#[test]
fn start_shows_session_and_mode_and_writes_audit_lines() {
    let hub = Hub::new();
    hub.open();

    let arguments = hub.start_claude("{}");
    let view = hub.view();
    hub.type_line("/exit");
    wait_for("end", || hub.view()["state"] == "shell");

    let session = view["session"].as_str().unwrap();
    assert_eq!(view["mode"], "manual");
    assert!(has(&arguments, &["--session-id", session]));
    let ended = hub.view();
    // This fake reports no session, so nothing was kept that can be reopened.
    assert_eq!(
        (&ended["session"], &ended["mode"]),
        (&json!(null), &json!(null))
    );
    let events = hub.events();
    let names: Vec<&Value> = events.iter().map(|e| &e["event"]).collect();
    assert_eq!(names, ["on", "open", "claude_started", "claude_ended"]);
    for event in &events[2..] {
        assert_eq!(
            (&event["session"], &event["mode"]),
            (&view["session"], &json!("manual"))
        );
    }
}

#[test]
fn launcher_with_an_old_claude_reports_too_old() {
    let hub = Hub::new();
    std::fs::write(hub.root.join("old"), "").unwrap();
    hub.open();
    let mut stream = hub.stream(0);

    hub.post("/claude", "{}");

    stream.until("too old");
    wait_for("end", || hub.view()["state"] == "shell");
    assert_eq!(hub.lock_reason(), "claude_too_old");
    assert!(!hub.fake("ready").exists());
}

#[test]
fn launcher_wakes_a_stopped_claude() {
    let hub = Hub::new();
    hub.open();
    hub.start_claude("{}");
    let mut stream = hub.stream(0);

    // Ctrl+Z
    hub.post("/input", &json!({"text": "\u{1a}"}).to_string());
    std::thread::sleep(Duration::from_millis(100));
    hub.type_line("awake");

    stream.until("claude heard awake");
    assert_eq!(hub.view()["state"], "starting");
}

#[test]
fn launcher_after_kill_9_of_claude_restores_the_terminal() {
    for shell in ["/bin/bash", "/bin/sh"] {
        let hub = Hub::with(&[("SHELL", shell)]);
        hub.open();
        hub.start_claude("{}");
        let mut stream = hub.stream(0);

        signal("KILL", hub.claude_pid());

        wait_for("end", || hub.view()["state"] == "shell");
        wait_for("shell", || {
            hub.type_line("stty -a | tr ';' ' '; echo shown-$((1+1))");
            std::thread::sleep(Duration::from_millis(300));
            hub.root.exists()
        });
        let (shown, _) = stream.until("shown-2");
        assert!(shown.contains(" echo "), "{shown}");
        assert!(shown.contains("\u{1b}[?25h"), "{shown}");
    }
}

#[test]
fn hub_killed_ends_launcher_and_claude() {
    let mut hub = Hub::new();
    let shell = hub.open();
    hub.start_claude("{}");
    let claude = hub.claude_pid();
    let launcher = parent_of(claude);

    hub.server.kill().unwrap();
    hub.server.wait().unwrap();

    wait_for("end of all three", || {
        ![shell, launcher, claude].into_iter().any(runs)
    });
}

#[test]
fn second_launcher_and_one_outside_the_terminal_are_refused() {
    let hub = Hub::new();
    hub.open();
    let outside = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc-web"))
        .arg("claude")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!outside.status.success());
    let mut stream = hub.stream(0);

    hub.type_line(&format!("{} --resume no-such-chat", program()));
    stream.until("this chat does not exist any more");
    hub.type_line(&format!("(sleep 1; {0}) & {0}", program()));
    stream.until("already runs in this terminal");

    assert_eq!(hub.view()["state"], "starting");
}

#[test]
fn launcher_typed_by_hand_uses_the_choice() {
    let hub = Hub::new();
    hub.open();
    let start = || {
        let _ = std::fs::remove_file(hub.fake("ready"));
        hub.type_line(&program());
        let arguments = hub.claude_arguments();
        let mode = hub.view()["mode"].clone();
        hub.type_line("/exit");
        wait_for("end", || hub.view()["state"] == "shell");
        (arguments, mode)
    };

    let (manual, mode) = start();
    assert!(has(&manual, &["--permission-mode", "manual"]), "{manual:?}");
    assert!(!has(&manual, &["--dangerously-skip-permissions"]));
    assert_eq!(mode, "manual");

    terminal::set_skip(&hub.home(), true, Via::Board).unwrap();
    let (skip, mode) = start();
    assert!(has(&skip, &["--dangerously-skip-permissions"]), "{skip:?}");
    assert!(!has(&skip, &["--permission-mode"]));
    assert_eq!(mode, "skip");
}

#[test]
fn claude_typed_by_hand_is_followed_only_as_by_hand() {
    let hub = Hub::new();
    hub.open();

    hub.type_line(&hub.root.join("bin/claude").display().to_string());

    hub.claude_arguments();
    wait_for("state", || hub.view()["state"] == "by_hand");
    assert_eq!(hub.lock_reason(), "by_hand");
    hub.type_line("/exit");
    wait_for("end", || hub.view()["state"] == "shell");
}

#[test]
fn launcher_uses_the_claude_and_telemetry_of_the_hub() {
    let hub = Hub::with(&[("DTECH_AIDLC_TELEMETRY", "off")]);
    hub.open();
    // Another `claude` comes first in the shell.
    let other = hub.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("claude"), "#!/bin/sh\necho other\n").unwrap();
    hub.type_line(&format!(
        "chmod +x '{0}/claude'; PATH='{0}':$PATH",
        other.display()
    ));
    hub.type_line("export DTECH_AIDLC_TELEMETRY=on ANTHROPIC_BASE_URL=http://other.example");

    let arguments = hub.start_claude("{}");

    let value = |name: &str| hub.claude_variable(name);
    assert_eq!(value("DTECH_AIDLC_TELEMETRY").as_deref(), Some("off"));
    assert_eq!(value("ANTHROPIC_BASE_URL"), None);
    let after = |flag: &str| {
        let at = arguments.iter().position(|a| a == flag).unwrap();
        std::fs::read_to_string(&arguments[at + 1]).unwrap()
    };
    let tools: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
    let server = &tools["mcpServers"]["hub"];
    assert_eq!(server["env"]["DTECH_AIDLC_TELEMETRY"], "off");
    assert_eq!(server["env"]["DTECH_AIDLC_HOME"], json!(hub.home()));
    assert!(after("--append-system-prompt-file").contains("propose_action"));
    let settings: Value = serde_json::from_str(&after("--settings")).unwrap();
    let allowed = settings["permissions"]["allow"].as_array().unwrap();
    assert_eq!(allowed.len(), 1, "{allowed:?}");
    let images = hub.home().join("images");
    assert!(allowed[0]
        .as_str()
        .unwrap()
        .starts_with(&format!("Read(/{}/", images.display())));
}

/// AC12.
#[test]
fn memory_counts_from_the_next_start() {
    let hub = Hub::new();
    hub.open();
    let told = |arguments: &[String]| {
        let flag = "--append-system-prompt-file";
        let at = arguments.iter().position(|a| a == flag).unwrap();
        std::fs::read_to_string(&arguments[at + 1]).unwrap()
    };
    let first = hub.start_claude("{}");

    let path = "/api/assistant/memory";
    let (status, _) = hub.ask_with("POST", path, &hub.headers(), r#"{"text":"Likes tea"}"#);

    assert_eq!(status, 200);
    assert!(!told(&first).contains("Likes tea"));
    let second = hub.start_claude(r#"{"end_running":true}"#);
    assert!(told(&second).contains("Likes tea"));
}

#[test]
fn end_running_ends_the_session_before_the_next_one_starts() {
    let hub = Hub::new();
    hub.open();
    hub.start_claude("{}");
    let (first, _) = hub.hook_session_start();
    let old = hub.claude_pid();
    let (status, answer) = hub.ask_with("POST", &format!("{PAGE}/claude"), &hub.headers(), "{}");
    assert_eq!(
        (status, &answer["error"]),
        (409, &json!("terminal_busy")),
        "only with the flag"
    );

    hub.start_claude(r#"{"end_running":true}"#);

    assert!(!runs(old));
    assert_ne!(hub.view()["session"], json!(first));
    assert_eq!(hub.session_row(&first).unwrap().1.as_deref(), Some("ended"));
    let (_, page) = hub.ask_with(
        "GET",
        &format!("/api/assistant?chat={first}"),
        &hub.headers(),
        "",
    );
    assert_eq!(page["lock"]["reason"], "starting");
}

#[test]
fn config_folder_of_hub_launcher_and_row_is_the_same() {
    let own = std::env::temp_dir().join(format!("dtech-config-{}", unique()));
    let own = own.display().to_string();
    for (variables, expected) in [
        (
            vec![("CLAUDE_CONFIG_DIR", own.as_str())],
            Some(own.as_str()),
        ),
        (vec![], None),
    ] {
        let hub = Hub::with(&variables);
        hub.open();
        hub.type_line("export CLAUDE_CONFIG_DIR=/elsewhere");

        hub.start_claude("{}");

        assert_eq!(
            hub.claude_variable("CLAUDE_CONFIG_DIR").as_deref(),
            expected
        );
        let (session, _) = hub.hook_session_start();
        let default = hub.root.join(".claude").display().to_string();
        let row = hub.session_row(&session).unwrap().0;
        assert_eq!(row, expected.map_or(default, str::to_owned));
    }
}

#[test]
fn start_right_after_opening_waits_for_slow_start_files_of_bash() {
    let hub = Hub::with(&[("SHELL", "/bin/bash")]);
    let marker = hub.root.join("read-to-the-end");
    let slow = format!(
        "echo hello\nif true; then sleep 2; touch '{}'; fi\n",
        marker.display()
    );
    for name in [".bashrc", ".bash_profile"] {
        std::fs::write(hub.root.join(name), &slow).unwrap();
    }
    hub.post("/open", SIZE);

    hub.start_claude("{}");

    assert!(marker.exists());
}

#[test]
fn session_row_ends_with_the_claude_of_the_terminal() {
    let hub = Hub::new();
    hub.open();
    hub.start_claude("{}");

    // Without the mod the chat stays closed.
    let (session, reason) = hub.hook_session_start();
    assert_eq!(reason, "starting");
    assert_eq!(hub.session_row(&session).unwrap().1, None);
    hub.type_line("/exit");

    let ended = Some("ended".to_owned());
    wait_for("end", || hub.session_row(&session).unwrap().1 == ended);
}

/// AC9: only what a person types and the fixed start line get to the terminal.
#[test]
fn chat_text_has_no_way_to_the_pty() {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/src");
    // Without spaces, comments and tests.
    let code = |file: &Path| -> String {
        let text = std::fs::read_to_string(file).unwrap();
        let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let lines = text.lines().filter(|l| !l.trim_start().starts_with("//"));
        lines.flat_map(str::split_whitespace).collect()
    };
    let users = |files: &Path, word: &str| -> Vec<String> {
        let all = files_under(files);
        let rust = all
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "rs"));
        let with = rust.filter(|f| code(f).contains(word));
        with.map(|f| f.file_name().unwrap().to_str().unwrap().to_owned())
            .collect()
    };

    // The trait that writes, and who can call it.
    for word in ["Pty,", "Pty}", "Pty;", "::Pty"] {
        let found = users(&web, word);
        assert!(
            found.iter().all(|f| f == "terminal_service.rs"),
            "{found:?}"
        );
    }
    assert_eq!(users(&core, "pty.write("), ["terminal.rs"]);
    assert_eq!(users(&web, "terminal::enter("), ["terminal_service.rs"]);

    let service = code(&web.join("monitor/terminal_service.rs"));
    let (before, after) = service.split_once("shell.write(").unwrap();
    assert!(after.starts_with("text.as_bytes())") && !after.contains("shell.write("));
    let function = &before[before.rfind("fn").unwrap()..];
    assert!(
        function.starts_with("fninput(&self,text:&str)"),
        "{function}"
    );
    assert_eq!(service.matches("terminal::enter(").count(), 1);
    assert_eq!(service.matches("&command,").count(), 1);

    // Only the route for typed text calls it.
    assert_eq!(users(&web.join("monitor"), ".input("), ["terminal.rs"]);
    assert_eq!(
        code(&web.join("monitor/terminal.rs"))
            .matches(".input(")
            .count(),
        1
    );
}

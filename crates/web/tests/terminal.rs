//! Terminal view of a served hub: who gets in, what its stream sends, and that nothing is left.
#![cfg(unix)]

use dtech_aidlc_core::audit::{self, Scope, Via};
use dtech_aidlc_core::{home, hub, terminal, util};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = "/api/assistant/terminal";
const SIZE: &str = r#"{"cols":80,"rows":24}"#;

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
        let root = std::env::temp_dir().join(format!("dtech-term-{}", unique()));
        let home = root.join("home");
        hub::init(&home, &root.join("hub"), Some("Hub")).unwrap();
        terminal::turn_on(&home, Via::Cli).unwrap();
        let token = home::token_or_create(&home).unwrap();
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut server = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc-web"))
            .args(["--no-run", "--port", &port.to_string(), "--hub", "hub"])
            .current_dir(&home)
            .env("HOME", &root)
            .env("SHELL", "/bin/sh")
            .env("DTECH_AIDLC_HOME", &home)
            .env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
            .env("DTECH_AIDLC_GH", home.join("missing-gh"))
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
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
    /// The next event; none when the stream ended.
    fn next(&mut self) -> Option<Event> {
        let mut event = Event::default();
        loop {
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

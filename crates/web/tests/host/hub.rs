//! A served hub and what a person does in it, through its real routes.

use super::BIN;
use dtech_aidlc_core::{db, home, hub};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const SETTING: &str = "/api/settings/host-control";
/// A check of the sandbox starts several processes, and CI machines are slow.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// A hub that serves, wherever it was started.
pub struct Board {
    pub home: PathBuf,
    pub hub: PathBuf,
    /// The work folder of host commands.
    pub files: PathBuf,
    pub port: u16,
    pub token: String,
}

impl Board {
    pub fn turn_on(&self) -> Value {
        self.send("PUT", SETTING, json!({"on": true, "accept": true}))
    }

    pub fn send(&self, method: &str, path: &str, body: Value) -> Value {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(PATIENCE)).unwrap();
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let (at, token) = (format!("127.0.0.1:{}", self.port), &self.token);
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        let (_, body) = answer.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(body).unwrap_or_else(|_| panic!("{answer}"))
    }

    /// Stands for the model: a proposal in a chat. Then a person confirms it. Returns its number
    /// and the answer of the hub.
    pub fn decide(&self, command: &str) -> (i64, Value) {
        let c = db::open(&self.home).unwrap();
        let key = db::key(&self.hub);
        let folder = self.files.to_str().unwrap();
        let proposal = json!({"action": {"kind": "host_command", "command": command,
            "folder": folder, "limit_s": 120, "reason": "A test."}});
        c.execute(
            "INSERT OR IGNORE INTO assistant_chats(hub, id, title, created_ms, updated_ms)
             VALUES(?1, 'chat', 'Chat', 1, 1)",
            [&key],
        )
        .unwrap();
        c.execute(
            "INSERT INTO assistant_actions(hub, chat, state, at_ms, json)
             VALUES(?1, 'chat', 'open', CAST(strftime('%s', 'now') AS INTEGER) * 1000, ?2)",
            [&key, &proposal.to_string()],
        )
        .unwrap();
        let id = c.last_insert_rowid();
        let shown = json!({"command": command, "folder": folder, "limit_s": 120});
        let body = json!({"decision": "confirm", "shown": shown});
        (
            id,
            self.send("POST", &format!("/api/assistant/actions/{id}"), body),
        )
    }

    /// Confirms a command that has to start.
    pub fn confirm(&self, command: &str) -> i64 {
        let (id, told) = self.decide(command);
        assert_eq!(told["state"], "running", "{told}");
        id
    }

    pub fn view(&self, id: i64) -> Value {
        self.send(
            "GET",
            &format!("/api/assistant/host-actions/{id}"),
            Value::Null,
        )
    }

    pub fn ended(&self, id: i64) -> Value {
        wait_until("the command ends", PATIENCE, || {
            self.view(id)["state"] != "running"
        });
        self.view(id)
    }
}

/// A served hub with a home of its own, not in `/tmp`, which a command cannot use.
pub struct Hub {
    pub root: PathBuf,
    pub server: Child,
    pub board: Board,
}

impl Hub {
    /// With host control on.
    pub fn new() -> Hub {
        Hub::served_by(&[BIN.into()])
    }

    /// With host control on. `program` starts the web app; more arguments follow.
    pub fn served_by(program: &[String]) -> Hub {
        let root = new_root();
        let hub = Hub::at(&root, &root.join("home"), &root.join("hub"), program);
        let on = hub.board.turn_on();
        assert_eq!(on["on"], true, "{on}");
        hub
    }

    /// With the home and the hub in these folders, and host control off.
    pub fn at(root: &Path, home: &Path, hub: &Path, program: &[String]) -> Hub {
        std::fs::create_dir_all(root.join("me")).unwrap();
        hub::init(home, hub, Some("Hub")).unwrap();
        let token = home::token_or_create(home).unwrap();
        let (server, port) = serve(root, home, program);
        let board = Board {
            home: home.into(),
            hub: hub.into(),
            files: root.join("me/dtech-aidlc-files"),
            port,
            token,
        };
        Hub {
            root: root.into(),
            server,
            board,
        }
    }

    /// Starts the server again after it ended.
    pub fn restart(&mut self) {
        let program = [BIN.to_owned()];
        (self.server, self.board.port) = serve(&self.root, &self.board.home, &program);
    }
}

/// A folder name that no other test has.
pub fn new_root() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    PathBuf::from(format!("/var/tmp/aidlc-h-route-{}-{n}", std::process::id()))
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn serve(root: &Path, home: &Path, program: &[String]) -> (Child, u16) {
    let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = free.local_addr().unwrap().port().to_string();
    drop(free);
    let mut server = Command::new(&program[0])
        .args(&program[1..])
        .args(["--no-run", "--port", &port, "--hub", "hub"])
        .current_dir(home)
        .env("HOME", root.join("me"))
        .env("DTECH_AIDLC_HOME", home)
        // Never the real tools or keychain.
        .env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
        .env("DTECH_AIDLC_GH", home.join("missing-gh"))
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stderr.take().unwrap()).lines();
    let port = lines
        .by_ref()
        .map_while(Result::ok)
        .find_map(|l| {
            let (_, rest) = l.split_once("http://127.0.0.1:")?;
            rest.split('/').next()?.parse().ok()
        })
        .expect("a line with the address");
    // The pipe must not fill up.
    std::thread::spawn(move || lines.for_each(drop));
    (server, port)
}

pub fn wait_until(what: &str, longest: Duration, mut is_so: impl FnMut() -> bool) {
    let until = Instant::now() + longest;
    while !is_so() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

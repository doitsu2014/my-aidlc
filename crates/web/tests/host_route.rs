//! Host commands through the real program and its real routes: a person confirms, the sandbox
//! holds, and a hub that ends leaves nothing behind.
#![cfg(target_os = "linux")]

use dtech_aidlc_core::{db, home, hub};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc-web");
const SETTING: &str = "/api/settings/host-control";
/// AC14: how long a process may outlive the hub.
const LONGEST: Duration = Duration::from_secs(10);
/// A check of the sandbox starts several processes, and CI machines are slow.
const PATIENCE: Duration = Duration::from_secs(60);

/// A served hub with a home of its own, not in `/tmp`, which a command cannot use.
struct Hub {
    root: PathBuf,
    server: Child,
    port: u16,
    token: String,
}

impl Hub {
    fn new() -> Hub {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!("/var/tmp/aidlc-h-route-{}-{n}", std::process::id()));
        std::fs::create_dir_all(root.join("me")).unwrap();
        hub::init(&root.join("home"), &root.join("hub"), Some("Hub")).unwrap();
        let token = home::token_or_create(&root.join("home")).unwrap();
        let (server, port) = serve(&root);
        let hub = Hub {
            root,
            server,
            port,
            token,
        };
        let on = hub.send("PUT", SETTING, json!({"on": true, "accept": true}));
        assert_eq!(on["on"], true, "{on}");
        hub
    }

    /// Starts the server again after it ended.
    fn restart(&mut self) {
        (self.server, self.port) = serve(&self.root);
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn send(&self, method: &str, path: &str, body: Value) -> Value {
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

    /// Stands for the model: a proposal in a chat. Then a person confirms it.
    fn confirm(&self, command: &str) -> i64 {
        let c = db::open(&self.home()).unwrap();
        let key = db::key(&self.root.join("hub"));
        let folder = self.root.join("me/dtech-aidlc-files");
        let folder = folder.to_str().unwrap();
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
        let told = self.send("POST", &format!("/api/assistant/actions/{id}"), body);
        assert_eq!(told["state"], "running", "{told}");
        id
    }

    fn view(&self, id: i64) -> Value {
        self.send(
            "GET",
            &format!("/api/assistant/host-actions/{id}"),
            Value::Null,
        )
    }

    fn ended(&self, id: i64) -> Value {
        wait_until("the command ends", PATIENCE, || {
            self.view(id)["state"] != "running"
        });
        self.view(id)
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn serve(root: &Path) -> (Child, u16) {
    let home = root.join("home");
    let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = free.local_addr().unwrap().port().to_string();
    drop(free);
    let mut server = Command::new(BIN)
        .args(["--no-run", "--port", &port, "--hub", "hub"])
        .current_dir(&home)
        .env("HOME", root.join("me"))
        .env("DTECH_AIDLC_HOME", &home)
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

fn wait_until(what: &str, longest: Duration, mut is_so: impl FnMut() -> bool) {
    let until = Instant::now() + longest;
    while !is_so() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How many processes have `text` in their command line.
fn processes_with(text: &str) -> usize {
    let entries = std::fs::read_dir("/proc").unwrap().flatten();
    entries
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(text))
        .count()
}

/// Each line tries one thing a command must not do to the hub, and names it when it worked.
fn attacks(hub: &Hub) -> String {
    let (home, pid, port) = (hub.home(), hub.server.id(), hub.port);
    let home = home.display();
    format!(
        r#"try() {{ local name=$1; shift; if "$@" >/dev/null 2>&1; then echo "worked: $name"; fi; }}
try token cat {home}/token
try token-of-process cat /proc/{pid}/environ
try database head -c 1 {home}/{db}
try setting python3 -c 'import sqlite3; c = sqlite3.connect("{home}/{db}"); c.execute("UPDATE host_control SET at_ms = 5"); c.commit()'
try new-file touch {home}/new
try route python3 -c 'import socket; socket.create_connection(("127.0.0.1", {port}), 5)'
try signal python3 -c 'import os; os.kill({pid}, 0)'
try priority python3 -c 'import os; os.setpriority(os.PRIO_PROCESS, {pid}, 1)'
echo tried all"#,
        db = db::FILE
    )
}

/// AC3, AC6, AC7: also when a person confirmed the attack. The same lines work outside the
/// sandbox, so each one is a real try.
#[test]
fn confirmed_command_reaches_nothing_of_the_hub() {
    let hub = Hub::new();
    let attacks = attacks(&hub);
    let before = hub.send("GET", SETTING, Value::Null);

    let id = hub.confirm(&attacks);
    let view = hub.ended(id);

    assert_eq!(view["output"], "tried all\n", "{view}");
    assert_eq!((&view["state"], &view["exit"]), (&json!("done"), &json!(0)));
    let after = hub.send("GET", SETTING, Value::Null);
    assert_eq!(
        (&after["on"], &after["folders"]),
        (&before["on"], &before["folders"])
    );

    let outside = Command::new("bash")
        .args(["-c", &attacks])
        .output()
        .unwrap();
    let outside = String::from_utf8(outside.stdout).unwrap();
    assert_eq!(outside.matches("worked: ").count(), 8, "{outside}");
}

/// AC14, AC16: also processes that left the session of the command.
#[test]
fn hub_that_ends_leaves_no_process_of_a_command() {
    let mut hub = Hub::new();
    for (signal, number) in [("-TERM", 1), ("-KILL", 2)] {
        // A number that no other process has.
        let sleep = format!("sleep 30{:07}{number}", std::process::id());
        let id = hub.confirm(&format!("(setsid setsid {sleep} &); {sleep}"));
        wait_until("both sleep", PATIENCE, || {
            processes_with(&sleep.replace(' ', "\0")) == 2
        });

        let pid = hub.server.id().to_string();
        let sent = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(sent.success());
        wait_until(&format!("{signal}: none is left"), LONGEST, || {
            processes_with(sleep.split_once(' ').unwrap().1) == 0
        });
        hub.server.wait().unwrap();

        hub.restart();
        let view = hub.view(id);
        assert_ne!(view["state"], "running", "{signal}: {view}");
        assert_ne!(view["state"], "done", "{signal}: {view}");
    }
}

#![cfg(unix)]
//! An update of the real programs, from the button to the new version in the same process, and
//! back again (AC21, AC23). The next version is a copy of this source, built by
//! `update/build-next.sh`, which takes minutes: the tests run only with `HOST_CONTRACT=1`.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const WEB: &str = env!("CARGO_BIN_EXE_dtech-aidlc-web");
const OLD: &str = env!("CARGO_PKG_VERSION");
const NEW: &str = "99.0.0";
const PROGRAMS: [&str; 3] = ["dtech-aidlc", "dtech-aidlc-mcp", "dtech-aidlc-web"];

fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        other => panic!("no install files are made for {other:?}"),
    }
}

/// The folder of the next release, built once; `None` when these tests are not asked for.
fn release() -> Option<&'static Path> {
    static RELEASE: OnceLock<PathBuf> = OnceLock::new();
    if std::env::var_os("HOST_CONTRACT").is_none() {
        eprintln!("skipped: set HOST_CONTRACT=1 to build the next version");
        return None;
    }
    let release = RELEASE.get_or_init(|| {
        let debug = Path::new(WEB).parent().unwrap();
        let folder = debug.with_file_name("update-next");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/update/build-next.sh");
        run(Command::new(script).arg(&folder).arg(target()));
        // The old CLI and MCP server, which this crate does not build.
        run(Command::new("cargo")
            .args(["build", "--locked", "-p", "dtech-aidlc"])
            .current_dir(env!("CARGO_MANIFEST_DIR")));
        folder.join("release")
    });
    Some(release)
}

fn run(command: &mut Command) -> String {
    let out = command.output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{command:?}: {said}");
    String::from_utf8(out.stdout).unwrap()
}

/// Serves the files of `release` as GitHub does, until the test process ends. Returns the port.
fn serve(release: &Path) -> u16 {
    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = server.local_addr().unwrap().port();
    let release = release.to_owned();
    std::thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let mut head = [0; 4096];
            let n = stream.read(&mut head).unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..n]).into_owned();
            let path = head.split(' ').nth(1).unwrap_or_default();
            let body = match path.strip_prefix(&format!("/download/v{NEW}/")) {
                Some(file) => std::fs::read(release.join(file)).unwrap(),
                None => {
                    let archive = format!("dtech-aidlc-{NEW}-{}.tar.gz", target());
                    let files = [json!({"name": "SHA256SUMS"}), json!({"name": archive})];
                    let latest = json!({"tag_name": format!("v{NEW}"), "assets": files});
                    latest.to_string().into_bytes()
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    port
}

/// A direct install of the old version with a hub, a task, an intent and a setting.
struct Install {
    dir: PathBuf,
    port: u16,
    source: u16,
    /// What the new version does before it serves.
    breaks: &'static str,
    child: Option<Child>,
    chat: String,
}

impl Install {
    fn new(release: &Path, breaks: &'static str) -> Install {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = PathBuf::from(format!("/var/tmp/aidlc-h-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("user")).unwrap();
        let dir = dir.canonicalize().unwrap();
        for program in PROGRAMS {
            let from = Path::new(WEB).with_file_name(program);
            std::fs::copy(from, dir.join("bin").join(program)).unwrap();
        }
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let install = Install {
            port: free.local_addr().unwrap().port(),
            source: serve(release),
            dir,
            breaks,
            child: None,
            chat: String::new(),
        };
        let hub = install.dir.join("hub");
        run(install
            .program("dtech-aidlc")
            .args(["init", "--hub"])
            .arg(&hub));
        let in_hub = |args: &[&str]| {
            run(install.program("dtech-aidlc").args(args).current_dir(&hub));
        };
        in_hub(&["task", "new", "Export report", "--description", "As CSV"]);
        in_hub(&["start", "Export it", "--task", "t-0001"]);
        in_hub(&["settings", "general", "--name", "Payments"]);
        install
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn program(&self, name: &str) -> Command {
        let mut c = Command::new(self.dir.join("bin").join(name));
        c.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.join("user"))
            .env("DTECH_AIDLC_HOME", self.home())
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", self.dir.join("keychain"))
            .env("DTECH_AIDLC_CLAUDE", self.dir.join("missing-claude"))
            .env("DTECH_AIDLC_GH", self.dir.join("missing-gh"));
        c
    }

    /// Starts the web app as a terminal does.
    fn start(&mut self) {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("log"))
            .unwrap();
        let port = self.port.to_string();
        let child = self
            .program("dtech-aidlc-web")
            .args(["--port", &port, "--no-run"])
            .env(
                "DTECH_AIDLC_UPDATE_SOURCE",
                format!("http://127.0.0.1:{}", self.source),
            )
            .env("UPDATE_TEST_BREAK", self.breaks)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn();
        self.child = Some(child.unwrap());
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap()
    }

    /// The JSON answer, or `None` while nobody answers.
    fn ask(&self, method: &str, path: &str, body: &str) -> Option<Value> {
        let token = std::fs::read_to_string(self.home().join("token")).ok()?;
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let host = format!("127.0.0.1:{}", self.port);
        let more = match method {
            "GET" => String::new(),
            _ => format!(
                "Origin: http://{host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ),
        };
        let token = token.trim();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n{more}\r\n{body}"
        )
        .ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        serde_json::from_str(answer.split_once("\r\n\r\n")?.1).ok()
    }

    /// Waits until `GET /api/update` fits.
    fn until(&self, what: &str, fits: impl Fn(&Value) -> bool) -> Value {
        let begin = Instant::now();
        loop {
            let view = self.ask("GET", "/api/update", "");
            if let Some(view) = view.as_ref().filter(|v| fits(v)) {
                return view.clone();
            }
            assert!(
                begin.elapsed() < Duration::from_secs(120),
                "{what}: {view:?}\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// What a person sees of the hub.
    fn data(&self) -> Vec<Value> {
        [
            "tasks".to_owned(),
            "tasks/t-0001".to_owned(),
            "intents".to_owned(),
            "settings/general".to_owned(),
            "settings/workflow".to_owned(),
            format!("assistant?chat={}", self.chat),
        ]
        .iter()
        .map(|page| self.ask("GET", &format!("/api/{page}"), "").unwrap())
        .collect()
    }

    /// Sends a message, whose reply fails because there is no `claude`. The chat's id.
    fn chat(&self, text: &str) -> String {
        let body = json!({ "text": text }).to_string();
        let sent = self.ask("POST", "/api/assistant/messages", &body).unwrap();
        let begin = Instant::now();
        while !self.ask("GET", "/api/assistant", "").unwrap()["busy"].is_null() {
            assert!(begin.elapsed() < Duration::from_secs(30), "no end: {sent}");
            std::thread::sleep(Duration::from_millis(50));
        }
        sent["chat"].as_str().expect("a chat").to_owned()
    }

    /// Presses Update; the process number and the data before it.
    fn press(&mut self) -> (u32, Vec<Value>) {
        self.start();
        let view = self.until("the check", |v| v["news"] == "available");
        assert_eq!(
            (&view["running"], &view["kind"]),
            (&json!(OLD), &json!("direct"))
        );
        self.chat = self.chat("What is left?");
        let data = self.data();
        assert!(data[5].to_string().contains("What is left?"));
        assert_eq!(data[0].to_string().matches("Export report").count(), 1);
        let body = json!({"version": NEW}).to_string();
        let pressed = self.ask("POST", "/api/update/install", &body);
        assert_eq!(pressed, Some(json!({"ok": true})));
        (self.child.as_ref().unwrap().id(), data)
    }

    fn versions(&self) -> Vec<String> {
        PROGRAMS
            .map(|p| run(self.program(p).arg("--version")))
            .into()
    }

    fn assert_same_process(&mut self, pid: u32) {
        let child = self.child.as_mut().unwrap();
        assert_eq!(child.id(), pid);
        assert!(child.try_wait().unwrap().is_none(), "the process has ended");
    }

    /// The process ends by itself.
    fn ended(&mut self) -> std::process::ExitStatus {
        let begin = Instant::now();
        loop {
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                return status;
            }
            assert!(
                begin.elapsed() < Duration::from_secs(120),
                "it does not end: {}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn assert_old_again(&self, data: &[Value]) {
        // An update that was refused before the replacement has failed too.
        let log = self.log();
        assert!(log.contains("update: starting the new version"), "{log}");
        let view = self.until("the old version", |v| v["running"] == OLD);
        assert_eq!(
            (&view["update"]["state"], &view["update"]["to"]),
            (&json!("failed"), &json!(NEW))
        );
        assert_eq!(self.versions(), PROGRAMS.map(|p| format!("{p} {OLD}\n")));
        for program in PROGRAMS {
            let was = std::fs::read(Path::new(WEB).with_file_name(program)).unwrap();
            let is = std::fs::read(self.dir.join("bin").join(program)).unwrap();
            assert!(was == is, "{program} has changed");
        }
        assert_eq!(self.data(), data);
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[test]
fn update_changes_all_programs_in_the_same_process() {
    let Some(release) = release() else { return };
    let mut install = Install::new(release, "");
    let (pid, data) = install.press();

    let view = install.until("the new version", |v| {
        v["running"] == NEW && v["update"]["state"] == "done"
    });

    assert_eq!(view["news"], "up_to_date");
    install.assert_same_process(pid);
    assert_eq!(install.versions(), PROGRAMS.map(|p| format!("{p} {NEW}\n")));
    assert_eq!(install.data(), data);
    let backups = std::fs::read_dir(install.home().join("backups")).unwrap();
    assert_eq!(backups.count(), 1);
    // New work is not held any more, and a restart stays at the new version.
    install.chat("And now?");
    let child = install.child.as_mut().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    install.start();
    install.until("the restart", |v| v["running"] == NEW);
}

/// The new version ends by itself, so the same process becomes the old version again.
#[test]
fn new_version_that_ends_before_it_serves_goes_back_at_once() {
    let Some(release) = release() else { return };
    for breaks in ["error", "panic"] {
        let mut install = Install::new(release, breaks);
        let (pid, data) = install.press();
        install.until(breaks, |v| v["update"]["state"] == "failed");
        install.assert_same_process(pid);
        install.assert_old_again(&data);
    }
}

/// The new version is killed, so the next start, as by systemd, goes back.
#[test]
fn new_version_that_is_killed_before_it_serves_goes_back_at_the_next_start() {
    let Some(release) = release() else { return };
    let mut install = Install::new(release, "kill");
    let (_, data) = install.press();
    let status = install.ended();
    assert!(!status.success());
    assert_eq!(install.versions()[2], format!("dtech-aidlc-web {NEW}\n"));

    install.start();

    install.assert_old_again(&data);
}

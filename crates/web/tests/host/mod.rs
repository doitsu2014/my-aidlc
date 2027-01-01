//! What the contract tests of host control share: a fake home with a fake hub, never in `/tmp`
//! (a command cannot use it) and never the real home.

#![allow(dead_code)] // Each test program uses a part of it.

pub mod hub;

use dtech_aidlc_core::host_control::{Access, Folder};
use dtech_aidlc_core::host_run::job::{Job, Program, Targets, Task};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report, Reports, Stop};
use dtech_aidlc_core::host_sandbox::linux::landlock::Checked;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc-web");
pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A program whose first thread ends while its second goes on. `/proc` calls it a zombie then.
pub const WITHOUT_FIRST_THREAD: &str = r#"
import ctypes, threading, time
def second():
    time.sleep(0.1)
    open("hidden", "w").write("x")
    time.sleep(30)
threading.Thread(target=second).start()
ctypes.CDLL(None).pthread_exit(None)
"#;

/// The real program with a hidden subcommand.
pub fn program(subcommand: &str) -> Program {
    Program {
        path: BIN.into(),
        ..Program::this(subcommand)
    }
}

pub struct Fixture {
    pub root: PathBuf,
    /// Stands for the hub.
    pub hub: Child,
    /// Its own for each fixture, so tests at the same time do not see each other's processes.
    pub marker: u64,
}

/// What one supervised command gave.
#[derive(Debug)]
pub struct Ran {
    pub output: String,
    pub last: Option<Report>,
}

impl Ran {
    /// The output of a command that ended by itself with exit code 0.
    pub fn good(self) -> String {
        let good = Report::Ended {
            exit: Some(Exit::Code(0)),
            left: 0,
        };
        assert_eq!(self.last, Some(good), "{}", self.output);
        self.output
    }
}

/// Reads the reports to the end. The first must be `Ready`.
pub fn read(reports: &mut Reports) -> Ran {
    let first = reports.next();
    assert_eq!(first, Some(Report::Ready));
    let (mut output, mut last) = (Vec::new(), None);
    for report in reports {
        match report {
            Report::Output(bytes) => output.extend(bytes),
            other => last = Some(other),
        }
    }
    let output = String::from_utf8_lossy(&output).into_owned();
    Ran { output, last }
}

/// Waits until `is_so`, at most 15 seconds.
pub fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !is_so() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Fixture {
    pub fn new() -> Fixture {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!("/var/tmp/aidlc-h-{}-{n}", std::process::id()));
        for folder in ["home", "hub/.dtech-aidlc", "work/.tmp"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["token", "dtech-aidlc.db", "host-check"] {
            std::fs::write(root.join("home").join(file), TOKEN).unwrap();
        }
        let hub = Command::new("sleep")
            .arg("300")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let marker = 100 + u64::from(std::process::id() % 5_000) * 100 + n as u64;
        Fixture { root, hub, marker }
    }

    /// With the real web app as the hub, on the returned port.
    pub fn with_a_real_hub() -> (Fixture, u16) {
        let mut f = Fixture::new();
        let _ = f.hub.kill();
        let _ = f.hub.wait();
        let home = f.root.join("home");
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::create_dir_all(f.root.join("user")).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        f.hub = Command::new(BIN)
            .args(["--port", &port.to_string(), "--no-run"])
            .env_remove("DTECH_AIDLC_ROOT")
            .env_remove("DTECH_AIDLC_INTENT")
            .env("HOME", f.root.join("user"))
            .env("DTECH_AIDLC_HOME", &home)
            // Never a real program or key store.
            .env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
            .env("DTECH_AIDLC_GH", home.join("missing-gh"))
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        wait_until("the hub serves", || {
            TcpStream::connect(("127.0.0.1", port)).is_ok() && home.join("token").exists()
        });
        std::fs::write(home.join("host-check"), "").unwrap();
        (f, port)
    }

    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    pub fn job(&self, task: Task) -> Job {
        let work = Folder {
            path: self.work(),
            access: Access::Write,
        };
        Job {
            folders: vec![Checked::new(work).unwrap()],
            marker: self.marker,
            targets: Targets {
                hub_home: self.root.join("home"),
                hub_state: self.root.join("hub/.dtech-aidlc"),
                test_file: self.root.join("home/host-check"),
                port: 9,
                hub: self.hub.id(),
                supervisor: self.hub.id(),
            },
            task,
        }
    }

    pub fn command(&self, command: &str) -> Job {
        self.job(Task::Run {
            command: command.into(),
            start: self.work(),
            user: "me".into(),
            language: "C.UTF-8".into(),
        })
    }

    /// Starts `command` as the hub does.
    pub fn start(&self, command: &str) -> (Stop, Reports) {
        supervise::start(&program("host-supervise"), &self.command(command)).unwrap()
    }

    pub fn run(&self, command: &str) -> Ran {
        let (_stop, mut reports) = self.start(command);
        read(&mut reports)
    }

    pub fn assert_no_process(&self) {
        let left = self.processes();
        assert!(left.is_empty(), "{left:?}");
    }

    /// All processes of the fixture's commands, read here and not with the code under test.
    pub fn processes(&self) -> Vec<i32> {
        let entries = std::fs::read_dir("/proc").unwrap().flatten();
        let numbers = entries.filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
        numbers
            .filter(|pid| {
                let limits = std::fs::read_to_string(format!("/proc/{pid}/limits"));
                let line = |l: &str| {
                    let mut words = l.strip_prefix("Max msgqueue size")?.split_whitespace();
                    words.next()?.parse::<u64>().ok()
                };
                let state = std::fs::read_to_string(format!("/proc/{pid}/stat"));
                limits.is_ok_and(|l| l.lines().find_map(line) == Some(self.marker))
                    && state.is_ok_and(|s| !is_over(&s))
            })
            .collect()
    }
}

/// A process that has ended has one thread; with more, only its first one is over.
fn is_over(stat: &str) -> bool {
    let after_name = stat.rsplit_once(") ").unwrap().1;
    let fields: Vec<&str> = after_name.split(' ').collect();
    fields[0] == "Z" && fields[17] == "1"
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.hub.kill();
        let _ = self.hub.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

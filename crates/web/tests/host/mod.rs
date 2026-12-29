//! What the contract tests of host control share: a fake home with a fake hub, never in `/tmp`
//! (a command cannot use it) and never the real home.

use dtech_aidlc_core::host_control::{Access, Folder};
use dtech_aidlc_core::host_run::job::{Job, Program, Targets, Task};
use dtech_aidlc_core::host_sandbox::linux::landlock::Checked;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_dtech-aidlc-web");
pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";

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
        Fixture { root, hub }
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
            marker: 4_711,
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.hub.kill();
        let _ = self.hub.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

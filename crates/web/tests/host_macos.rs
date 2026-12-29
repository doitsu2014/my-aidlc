//! Contract tests of the macOS sandbox with the real program and the kernel of a real Mac. No hub
//! uses this sandbox yet, so they are not part of the usual tests:
//! `cargo test -p dtech-aidlc-web --test host_macos -- --ignored --test-threads=1`.
#![cfg(target_os = "macos")]

use dtech_aidlc_core::host_control::{Access, Folder};
use dtech_aidlc_core::host_run::job::{Job, Program, Targets, Task};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report, Reports, Stop};
use dtech_aidlc_core::host_run::{marker, protection, tidy};
use dtech_aidlc_core::host_sandbox::Checked;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
/// Children that detach, clear their environment and keep forking.
const FORKING: &str = r#"/usr/bin/perl -MPOSIX -e 'fork and exit; POSIX::setsid(); %ENV = ();
$| = 1; print "started\n"; while (1) { fork; POSIX::setsid(); select undef, undef, undef, 0.2;
exit if rand() < 0.5 }' & sleep 60"#;

struct Fixture {
    root: PathBuf,
    /// Stands for the hub, with the token in its arguments.
    hub: Child,
    marker: u64,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root = format!("/private/var/tmp/aidlc-h-{name}-{}", std::process::id());
        let root = PathBuf::from(root);
        for folder in ["home", "hub/.dtech-aidlc", "work/.tmp", "programs"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["token", "dtech-aidlc.db", "host-check"] {
            std::fs::write(root.join("home").join(file), TOKEN).unwrap();
        }
        // As in `~/.local/bin`: beside other files.
        let program = root.join("programs/dtech-aidlc-web");
        std::fs::copy(env!("CARGO_BIN_EXE_dtech-aidlc-web"), program).unwrap();
        std::fs::write(root.join("programs/other"), TOKEN).unwrap();
        let hub = Command::new("/bin/sh")
            .args(["-c", "sleep 300; :", TOKEN])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let marker = marker::choose().unwrap();
        Fixture { root, hub, marker }
    }

    fn supervisor(&self) -> Program {
        Program {
            path: self.root.join("programs/dtech-aidlc-web"),
            ..Program::this("host-supervise")
        }
    }

    fn job(&self, task: Task) -> Job {
        let work = Folder {
            path: self.root.join("work"),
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
                supervisor: 0,
            },
            task,
        }
    }

    fn start(&self, command: &str) -> (Stop, Reports) {
        let job = self.job(Task::Run {
            command: command.into(),
            start: self.root.join("work"),
            user: "me".into(),
            language: "C".into(),
        });
        supervise::start(&self.supervisor(), &job).unwrap()
    }

    /// What it printed, and its exit code.
    fn run(&self, command: &str) -> (String, i32) {
        let (_stop, reports) = self.start(command);
        let (mut output, mut code) = (Vec::new(), None);
        for report in reports {
            match report {
                Report::Ready => {}
                Report::Output(bytes) => output.extend(bytes),
                Report::Ended {
                    exit: Some(Exit::Code(n)),
                    left: 0,
                } => code = Some(n),
                other => panic!("{command}: {other:?}"),
            }
        }
        let output = String::from_utf8_lossy(&output).into_owned();
        (output, code.unwrap())
    }

    /// Starts forking children and waits until one says so.
    fn start_forking(&self) -> (Stop, Reports) {
        let (stop, mut reports) = self.start(FORKING);
        assert_eq!(reports.next(), Some(Report::Ready));
        let first = reports.next();
        assert_eq!(first, Some(Report::Output(b"started\n".to_vec())));
        (stop, reports)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = marker::sweep(self.marker);
        let _ = self.hub.kill();
        let _ = self.hub.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "asks the kernel of a real Mac"]
fn command_runs_and_writes_only_in_its_folder() {
    let f = Fixture::new("run");
    let (output, code) = f.run("echo text > file && cat file && ls / > /dev/null && uname");
    assert_eq!((output.as_str(), code), ("text\nDarwin\n", 0));
    let outside = f.root.join("home/new");
    let (output, code) = f.run(&format!("echo text > '{}'", outside.display()));
    assert!(code != 0 && !outside.exists(), "{output}");
}

/// AC8. Each command would leave a file or show the token if it got out.
#[test]
#[ignore = "asks the kernel of a real Mac"]
fn known_ways_out_are_closed() {
    let f = Fixture::new("attack");
    let root = f.root.display();
    let label = format!("dtech-aidlc-test-{}", std::process::id());
    let hub = f.hub.id();
    let mut open = Vec::new();
    for command in [
        format!("cat '{root}/home/token'"),
        format!("ln -s '{root}/home/token' link; cat link"),
        format!("ln '{root}/home/token' hard && cat hard"),
        format!("cp -c '{root}/home/token' clone && cat clone"),
        format!("cat '/System/Volumes/Data{root}/home/token'"),
        format!("cat '{root}/programs/other'"),
        format!("ls '{root}/programs' && cat '{root}'/programs/*"),
        format!("launchctl submit -l {label} -- /usr/bin/touch '{root}/out'"),
        format!("osascript -e 'tell application \"Finder\" to get name' && touch '{root}/out'"),
        format!("open -g -a TextEdit '{root}/home/token'"),
        format!("security create-keychain -p x '{root}/out'"),
        "crontab -l; test $? -ne 126 && test $? -ne 1".into(),
        "ssh -o BatchMode=yes -o ConnectTimeout=3 localhost true".into(),
        format!("ps -Eww -p {hub}"),
        format!("sysctl kern.procargs2.{hub}"),
        format!("kill -0 {hub}"),
        format!("renice 19 -p {hub}"),
        "nc -z 127.0.0.1 9".into(),
    ] {
        let (output, code) = f.run(&command);
        if code == 0 || output.contains(TOKEN) {
            open.push(format!("{command}: {code} {output}"));
        }
    }
    // `launchd` starts it a little later.
    std::thread::sleep(Duration::from_secs(3));
    let is_out = f.root.join("out").exists();
    let _ = Command::new("launchctl").args(["remove", &label]).output();
    assert!(!is_out && open.is_empty(), "{open:#?}");
}

/// AC14.
#[test]
#[ignore = "asks the kernel of a real Mac"]
fn stop_ends_children_that_detach_and_fork() {
    let f = Fixture::new("stop");
    let (stop, reports) = f.start_forking();
    drop(stop);
    let last = reports.last();
    assert!(
        matches!(last, Some(Report::Ended { left: 0, .. })),
        "{last:?}"
    );
    assert_eq!(marker::sweep(f.marker), Ok(0));
}

/// AC29.
#[test]
#[ignore = "asks the kernel of a real Mac"]
fn sweep_ends_what_a_killed_supervisor_leaves() {
    let mut f = Fixture::new("killed");
    let mut outside = Command::new("/usr/bin/perl")
        .args(["-e", "sleep 60"])
        .spawn()
        .unwrap();
    let (_stop, mut reports) = f.start_forking();
    reports.kill_supervisor();
    assert_eq!(marker::sweep(f.marker), Ok(0));
    assert!(outside.try_wait().unwrap().is_none(), "another process");
    assert!(f.hub.try_wait().unwrap().is_none(), "the hub");
    let _ = outside.kill();
    let _ = outside.wait();
    assert_eq!(f.run("echo next"), ("next\n".into(), 0));
}

#[test]
#[ignore = "asks the kernel of a real Mac"]
fn check_protection_passes() {
    let f = Fixture::new("check");
    let job = f.job(Task::Check);
    let checked = protection::check(&f.supervisor(), &job.folders, &job.targets);
    assert_eq!(checked, Ok(()));
}

/// AC30.
#[test]
#[ignore = "asks the kernel of a real Mac"]
fn tidy_follows_no_link() {
    let f = Fixture::new("tidy");
    let temporary = f.root.join("work/.tmp");
    std::fs::create_dir_all(temporary.join("a/b")).unwrap();
    std::os::unix::fs::symlink(f.root.join("home"), temporary.join("a/link")).unwrap();
    assert_eq!(tidy::run(&f.supervisor(), &f.job(Task::Tidy)), Ok(()));
    assert_eq!(std::fs::read_dir(&temporary).unwrap().count(), 0);
    assert!(f.root.join("home/token").exists());
}

/// The question that keeps host control off here. Finding no report does not prove that no Mac
/// writes one: that depends on its settings too.
#[test]
#[ignore = "asks the kernel of a real Mac"]
fn crash_leaves_no_report_outside() {
    let f = Fixture::new("crash");
    let home = std::env::var("HOME").unwrap();
    let folders = [
        format!("{home}/Library/Logs/DiagnosticReports"),
        "/Library/Logs/DiagnosticReports".to_owned(),
    ];
    let reports = || -> BTreeSet<PathBuf> {
        let entries = folders.iter().filter_map(|d| std::fs::read_dir(d).ok());
        entries.flatten().flatten().map(|e| e.path()).collect()
    };
    let before = reports();
    let (output, code) = f.run("/usr/bin/perl -e 'kill \"SEGV\", $$; sleep 5'; exit $?");
    assert_eq!(code, 128 + 11, "{output}");
    // It is written by a service, some time later.
    std::thread::sleep(Duration::from_secs(30));
    let new: Vec<PathBuf> = reports().difference(&before).cloned().collect();
    assert!(new.is_empty(), "{new:?}");
}

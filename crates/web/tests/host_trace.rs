//! Contract test with a trace of all file calls: the part of a run that is not confined does
//! nothing below a folder that commands can write (AC30). `STRACE` names the program to use.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::job::{Job, Program, Task};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report};
use host::hub::Hub;
use host::{program, Fixture, BIN};
use std::collections::HashSet;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

/// Every call that uses a path, an open folder or a new process.
const CALLS: &str = "trace=%file,getdents64,fchmod,fchown,ftruncate,clone,clone3,fork,vfork";

fn strace() -> Option<String> {
    let name = std::env::var("STRACE").unwrap_or("strace".into());
    let found = Command::new("sh")
        .args(["-c", "command -v \"$0\"", &name])
        .output()
        .unwrap();
    if !found.status.success() {
        let is_contract = std::env::var_os("HOST_CONTRACT").is_some();
        assert!(!is_contract, "{name} is missing; STRACE can name it");
        return None;
    }
    Some(String::from_utf8(found.stdout).unwrap().trim().into())
}

/// The arguments of strace before the program.
fn options(log: &Path) -> Vec<String> {
    let mut all = ["-f", "-y", "-qq", "-s", "4096", "-e", CALLS, "-o"]
        .map(str::to_owned)
        .to_vec();
    all.push(log.display().to_string());
    all
}

/// Runs the job under a real `host-supervise` with a trace.
fn traced(f: &Fixture, strace: &str, job: &Job) -> String {
    let log = f.root.join("trace");
    let supervisor = program("host-supervise");
    let mut args: Vec<_> = options(&log).into_iter().map(Into::into).collect();
    args.push(supervisor.path.into());
    args.extend(supervisor.args);
    let traced = Program {
        path: strace.into(),
        args,
        env: Vec::new(),
    };
    let (_stop, reports) = supervise::start(&traced, job).unwrap();
    let last = reports.last();
    let good = Report::Ended {
        exit: Some(Exit::Code(0)),
        left: 0,
    };
    assert_eq!(last, Some(good));
    std::fs::read_to_string(log).unwrap()
}

/// The number of the process and its call.
fn call(line: &str) -> (&str, &str) {
    let (pid, call) = line.split_once(' ').unwrap_or((line, ""));
    (pid, call.trim_start())
}

/// The process that a line of the trace has started, also when strace shows the end of the call on
/// a line of its own.
fn started(call: &str) -> Option<&str> {
    let is_new = ["clone", "fork", "vfork"]
        .iter()
        .any(|name| call.starts_with(name) || call.starts_with(&format!("<... {name}")));
    let (_, child) = call.rsplit_once("= ").filter(|_| is_new)?;
    child.split(['<', ' ']).next()
}

/// The calls of the supervisor, and those of `host-inner` and everything it started.
fn split(trace: &str) -> (Vec<&str>, Vec<&str>) {
    let is_inner = |call: &str| call.starts_with("execve(") && call.contains("\"host-inner\"");
    let mut families = HashSet::new();
    families.extend(
        trace
            .lines()
            .map(call)
            .filter(|c| is_inner(c.1))
            .map(|c| c.0),
    );
    // A process can have a line before the one of its parent that names it, so look at all lines
    // until no process is added.
    loop {
        let known = families.len();
        for (pid, call) in trace.lines().map(call) {
            if families.contains(pid) {
                families.extend(started(call));
            }
        }
        if families.len() == known {
            break;
        }
    }
    // Until it becomes `host-inner`, a process is still a part of the supervisor.
    let first: HashSet<&str> = trace
        .lines()
        .map(call)
        .filter(|(_, call)| is_inner(call))
        .map(|(pid, _)| pid)
        .collect();
    let mut is_inner_now = HashSet::new();
    trace.lines().partition(|line| {
        let (pid, call) = call(line);
        if is_inner(call) {
            is_inner_now.insert(pid);
        }
        !families.contains(pid) || (first.contains(pid) && !is_inner_now.contains(pid))
    })
}

#[test]
fn supervisor_uses_nothing_below_a_writable_folder() {
    let Some(strace) = strace() else { return };
    let f = Fixture::new();
    let work = f.work().display().to_string();
    symlink(f.root.join("home"), f.work().join(".tmp/home")).unwrap();
    std::fs::create_dir_all(f.work().join(".tmp/a/b")).unwrap();
    std::fs::write(f.work().join(".tmp/a/b/file"), "x").unwrap();
    let command = "mkdir -p d/e; echo x > d/e/f; (setsid sleep 30 &); cat d/e/f; rm -r d";
    for (what, job, seen) in [
        ("a command", f.command(command), "d/e/f"),
        ("tidy", f.job(Task::Tidy), "\"file\""),
    ] {
        let trace = traced(&f, &strace, &job);
        let (outside, inside) = split(&trace);
        // The trace sees both parts, so an empty answer below means something.
        assert!(inside.iter().any(|l| l.contains(seen)), "{what}: {trace}");
        let own = outside.iter().any(|l| l.contains("/proc/meminfo"));
        assert!(own, "{what}: the supervisor holds this file\n{trace}");
        let wrong: Vec<_> = outside.iter().filter(|l| l.contains(&work)).collect();
        assert!(wrong.is_empty(), "{what}: {wrong:#?}");
        // A path that does not start at the top would hide a folder.
        let entered: Vec<_> = outside
            .iter()
            .filter(|l| l.contains("chdir(") && !l.contains("chdir(\"/\""))
            .collect();
        assert!(entered.is_empty(), "{what}: {entered:#?}");
    }
}

/// Whether a call of the hub or the supervisor uses more of the folder `work` than itself: looking
/// at it and opening it are allowed, for the rules need to know which folder it is.
fn is_below(call: &str, work: &str) -> bool {
    if !call.contains(work) {
        return false;
    }
    let name = call.split('(').next().unwrap_or_default();
    let only_looks = [
        "open",
        "openat",
        "openat2",
        "stat",
        "lstat",
        "statx",
        "newfstatat",
        "readlink",
        "readlinkat",
        "access",
        "faccessat",
        "faccessat2",
        "mkdir",
        "mkdirat",
    ];
    let has_a_path_below = call.contains(&format!("{work}/"));
    // A name after an open folder starts there; an empty one means the folder itself.
    let inside = format!("<{work}>, \"");
    let has_a_name_below = call
        .split(&inside)
        .skip(1)
        .any(|name| !name.starts_with('"'));
    !only_looks.contains(&name) || has_a_path_below || has_a_name_below
}

#[test]
fn below_a_folder_is_told_from_the_folder() {
    for allowed in [
        "openat(AT_FDCWD</>, \"/w\", O_RDONLY|O_PATH) = 5</w>",
        "statx(5</w>, \"\", AT_EMPTY_PATH, STATX_ALL, 0x7) = 0",
        "readlink(\"/w\", 0x7, 4095) = -1 EINVAL (Invalid argument)",
        "openat(AT_FDCWD</>, \"/x\", O_RDONLY) = 5</x>",
    ] {
        assert!(!is_below(allowed, "/w"), "{allowed}");
    }
    for wrong in [
        "openat(AT_FDCWD</>, \"/w/.tmp\", O_RDONLY) = 5</w/.tmp>",
        "openat(5</w>, \".tmp\", O_RDONLY) = 6</x>",
        "newfstatat(5</w>, \"a\", 0x7, 0) = 0",
        "getdents64(5</w>, 0x7, 32768) = 48",
        "unlink(\"/w\") = 0",
        "chdir(\"/w\") = 0",
    ] {
        assert!(is_below(wrong, "/w"), "{wrong}");
    }
}

/// AC30 with the real hub: from turning it on to the end of a confirmed command, whose temporary
/// folder is emptied before and after it.
#[test]
fn hub_uses_nothing_below_a_writable_folder() {
    let Some(strace) = strace() else { return };
    let log = host::hub::new_root().with_extension("trace");
    // `-D`: strace runs beside the hub, so that ending the server ends the hub itself.
    let mut traced = vec![strace, "-D".into()];
    traced.extend(options(&log));
    traced.push(BIN.into());
    let hub = Hub::served_by(&traced);
    let work = hub.board.files.display().to_string();
    let command = format!(
        "mkdir -p d/e .tmp/a/b; echo x > d/e/f; echo x > .tmp/a/b/file; ln -s {} .tmp/home; \
         (setsid sleep 30 &); cat d/e/f",
        hub.board.home.display()
    );
    for _ in 0..2 {
        let view = hub.board.ended(hub.board.confirm(&command));
        assert_eq!(view["output"], "x\n", "{view}");
    }
    drop(hub);
    let trace = std::fs::read_to_string(&log).unwrap();
    std::fs::remove_file(&log).unwrap();

    let (outside, inside) = split(&trace);
    for seen in ["d/e/f", "\"file\""] {
        assert!(inside.iter().any(|l| l.contains(seen)), "{seen}");
    }
    // The trace has the calls of the hub itself, and it did open the folder.
    for own in ["host.lock", &format!("\"{work}\"")] {
        assert!(outside.iter().any(|l| l.contains(own)), "{own}");
    }
    // The same look finds the calls of the command itself.
    assert!(inside.iter().any(|l| is_below(call(l).1, &work)));
    let calls = outside.iter().map(|l| call(l).1);
    let wrong: Vec<_> = calls.filter(|c| is_below(c, &work)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let entered: Vec<_> = outside
        .iter()
        .filter(|l| l.contains("chdir(") && !l.contains("chdir(\"/\""))
        .collect();
    assert!(entered.is_empty(), "{entered:#?}");
}

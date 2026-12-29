//! Contract test with a trace of all file calls: the part of a run that is not confined does
//! nothing below a folder that commands can write (AC30). `STRACE` names the program to use.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::job::{Job, Program, Task};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report};
use host::{program, Fixture};
use std::collections::HashSet;
use std::os::unix::fs::symlink;
use std::process::Command;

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

/// Runs the job under a real `host-supervise` with a trace of every call that uses a path, an
/// open folder or a new process.
fn traced(f: &Fixture, strace: &str, job: &Job) -> String {
    let log = f.root.join("trace");
    let supervisor = program("host-supervise");
    let calls = "trace=%file,getdents64,fchmod,fchown,ftruncate,clone,clone3,fork,vfork";
    let mut args: Vec<_> = ["-f", "-y", "-qq", "-s", "4096", "-e", calls, "-o"]
        .map(Into::into)
        .to_vec();
    args.extend([log.clone().into(), supervisor.path.into()]);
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
            .filter(|l| l.contains("chdir(") && !l.contains("chdir(\"/\")"))
            .collect();
        assert!(entered.is_empty(), "{what}: {entered:#?}");
    }
}

//! Contract tests of the two processes around a host command, with the real program.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::job::{receive, Program, Task};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report};
use host::{program, read, wait_until, Fixture, WITHOUT_FIRST_THREAD};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Children that detach and keep forking.
const FORKING: &str = "loop() { while :; do (setsid sleep 30 &) ; sleep 0.02; done; }; \
    export -f loop; setsid bash -c loop & setsid bash -c loop & echo started; ";

/// AC10: this kernel gives every protection the check asks for.
#[test]
fn all_checks_pass_on_this_machine() {
    let f = Fixture::new();
    let started =
        program("host-inner").start_inner(&f.job(Task::Check), Stdio::inherit(), Stdio::inherit());
    let (mut child, mut channel) = started.unwrap();
    assert_eq!(receive(&mut channel).unwrap().unwrap(), "ready");
    assert_eq!(receive(&mut channel).unwrap(), None);
    assert!(child.wait().unwrap().success());
}

#[test]
fn check_through_the_supervisor_runs_no_command() {
    let f = Fixture::new();
    let job = f.job(Task::Check);
    let (_stop, mut reports) = supervise::start(&program("host-supervise"), &job).unwrap();
    assert_eq!(read(&mut reports).good(), "");
}

/// A job that takes too long is stopped, here before it could answer.
#[test]
fn check_that_takes_too_long_is_stopped() {
    let f = Fixture::new();
    let supervisor = program("host-supervise");
    let ended = supervise::complete(&supervisor, &f.command("sleep 60"), Duration::from_secs(1));
    assert_eq!(ended.unwrap_err().check, "supervisor");
    f.assert_no_process();
}

#[test]
fn failed_check_is_reported_and_nothing_runs() {
    let f = Fixture::new();
    let job = f.command("touch ran");
    std::fs::rename(f.work(), f.root.join("old")).unwrap();
    std::fs::create_dir(f.work()).unwrap();
    let (_stop, reports) = supervise::start(&program("host-supervise"), &job).unwrap();
    let all: Vec<Report> = reports.collect();
    assert!(
        matches!(&all[..], [Report::Failed { check, .. }] if check == "landlock"),
        "{all:?}"
    );
    assert!(!f.work().join("ran").exists());
    f.assert_no_process();
}

/// Exit codes and signals, and output and error output in the order they were written.
#[test]
fn output_and_exit_of_a_command_are_reported() {
    let f = Fixture::new();
    let ran = f.run("echo one; echo two >&2; echo three; exit 7");
    assert_eq!(ran.output, "one\ntwo\nthree\n");
    let ended = |exit| {
        Some(Report::Ended {
            exit: Some(exit),
            left: 0,
        })
    };
    assert_eq!(ran.last, ended(Exit::Code(7)));
    let ran = f.run("exec python3 -c 'import ctypes; ctypes.string_at(0)'");
    assert_eq!(ran.last, ended(Exit::Signal(11)));
}

/// The output can end before the shell does, and the other way round: neither is waited for twice.
#[test]
fn command_that_ends_is_reported_at_once() {
    let f = Fixture::new();
    for command in ["exit 0", "exec >&- 2>&-; sleep 0.1", "sleep 30 & exit 0"] {
        let start = Instant::now();
        assert_eq!(f.run(command).good(), "", "{command}");
        assert!(start.elapsed() < Duration::from_secs(5), "{command}");
    }
}

/// Build note 5: what a command prints is only output, also when it looks like a report.
#[test]
fn command_that_prints_report_frames_stays_running() {
    let f = Fixture::new();
    let forged = "{\"ended\":{\"code\":0,\"signal\":null,\"left\":0}}\n";
    let command = format!("printf '%s\\n' '{}'; sleep 1; echo real", forged.trim());
    let ran = f.run(&command);
    assert_eq!(ran.good(), format!("{forged}real\n"));
}

#[test]
fn command_holds_no_supervisor_descriptor() {
    let f = Fixture::new();
    let (stop, mut reports) = f.start("exec sleep 30");
    assert_eq!(reports.next(), Some(Report::Ready));
    let open = |pid: String| -> Vec<(String, String)> {
        let entries = std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap();
        let mut all: Vec<_> = entries
            .flatten()
            .map(|e| {
                let to = std::fs::read_link(e.path()).unwrap_or_default();
                let name = e.file_name().into_string().unwrap();
                (name, to.display().to_string())
            })
            .collect();
        all.sort();
        all
    };
    wait_until("the command runs", || {
        f.processes().len() == 1 && open(f.processes()[0].to_string()).len() == 3
    });
    let command = open(f.processes()[0].to_string());
    assert_eq!(command[0], ("0".into(), "/dev/null".into()));
    assert!(command[1].1.starts_with("pipe:"), "{command:?}");
    assert_eq!(command[1].1, command[2].1);
    let supervisor = open(reports.supervisor().to_string());
    for (number, to) in &supervisor[..2] {
        assert_ne!(*to, command[1].1, "{number}");
    }
    drop(stop);
    assert_eq!(reports.count(), 1);
}

/// What the parent of the hub left open is not the hub's: it reaches no command and stops none.
#[test]
fn descriptor_from_the_parent_of_the_hub_does_not_reach_a_command() {
    let f = Fixture::new();
    let supervisor = program("host-supervise");
    let mut args = vec![
        "-c".into(),
        "exec 142</dev/zero; exec \"$0\" \"$@\"".into(),
        supervisor.path.into_os_string(),
    ];
    args.extend(supervisor.args);
    let leaking = Program {
        path: "/bin/bash".into(),
        args,
        env: supervisor.env,
    };
    let command = "until [ -e go ]; do sleep 0.02; done; ls /proc/$$/fd; true";

    let (_stop, mut reports) = supervise::start(&leaking, &f.command(command)).unwrap();
    assert_eq!(reports.next(), Some(Report::Ready));
    let supervisor = reports.supervisor();
    let reached_the_supervisor = std::fs::read_link(format!("/proc/{supervisor}/fd/142"));
    std::fs::write(f.work().join("go"), "").unwrap();

    let output = reports.next();
    assert_eq!(output, Some(Report::Output(b"0\n1\n2\n".to_vec())));
    assert_eq!(reached_the_supervisor.unwrap(), Path::new("/dev/zero"));
}

/// AC14: closing the input is what the hub does for a stop and at the time limit, and what
/// happens when it is killed.
#[test]
fn detached_and_forking_children_are_gone_after_the_input_closes() {
    let f = Fixture::new();
    let (stop, mut reports) = f.start(&format!("{FORKING} sleep 60"));
    assert_eq!(reports.next(), Some(Report::Ready));
    wait_until("they fork", || f.processes().len() > 20);
    drop(stop);
    let last = reports.last();
    assert!(
        matches!(last, Some(Report::Ended { left: 0, .. })),
        "{last:?}"
    );
    f.assert_no_process();
}

/// AC14: the end of the shell ends its background jobs too.
#[test]
fn detached_and_forking_children_are_gone_after_the_shell_ends() {
    let f = Fixture::new();
    assert_eq!(f.run(&format!("{FORKING} sleep 0.5")).good(), "started\n");
    f.assert_no_process();
}

/// A real-time signal has no name, and the end of such a process is an end like any other. A
/// command cannot send one by number, but a timer of its own can.
#[test]
fn process_that_a_real_time_signal_ends_is_collected() {
    const TIMER: &str = r#"
import ctypes, struct, time
libc = ctypes.CDLL(None, use_errno=True)
event = ctypes.create_string_buffer(struct.pack("Pii", 0, 40, 0), 64)
timer = ctypes.c_void_p()
assert libc.timer_create(1, event, ctypes.byref(timer)) == 0
soon = struct.pack("qqqq", 0, 0, 0, 100_000_000)
assert libc.timer_settime(timer, 0, soon, None) == 0
time.sleep(30)
"#;
    let f = Fixture::new();
    std::fs::write(f.work().join("timer.py"), TIMER).unwrap();
    let orphan = "(setsid python3 timer.py &); sleep 1";
    for (command, exit) in [
        ("exec python3 timer.py", Exit::Signal(40)),
        (orphan, Exit::Code(0)),
    ] {
        let (stop, mut reports) = f.start(command);
        let (ended, is_ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || ended.send(read(&mut reports)));
        let ran = is_ended.recv_timeout(Duration::from_secs(5));
        drop(stop);
        let ran = ran.expect(command);
        let exit = Some(exit);
        let expected = Some(Report::Ended { exit, left: 0 });
        assert_eq!(ran.last, expected, "{command}: {}", ran.output);
    }
}

/// A process whose first thread has ended looks like one that is over, but its other threads run.
#[test]
fn process_without_its_first_thread_is_ended() {
    let f = Fixture::new();
    std::fs::write(f.work().join("hide.py"), WITHOUT_FIRST_THREAD).unwrap();
    let command = "setsid python3 hide.py & until [ -s hidden ]; do sleep 0.05; done; sleep 0.2";
    let start = Instant::now();
    assert_eq!(f.run(command).good(), "");
    f.assert_no_process();
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// A service manager sends its signal to every process of the hub. The hub decides what follows.
#[test]
fn supervisor_leaves_the_signal_to_end_to_the_hub() {
    let f = Fixture::new();
    let (_stop, mut reports) = f.start("sleep 0.5; echo done");
    assert_eq!(reports.next(), Some(Report::Ready));
    let pid = reports.supervisor().to_string();
    let sent = Command::new("kill").arg(&pid).status().unwrap();
    assert!(sent.success());
    let output: Vec<Report> = reports.collect();
    assert_eq!(output[0], Report::Output(b"done\n".to_vec()));
}

/// R9: it runs with a low priority, in a session of its own, and is the first to be ended when
/// memory runs out.
#[test]
fn command_has_a_low_priority_and_no_terminal() {
    let f = Fixture::new();
    let (stop, mut reports) = f.start("sleep 30");
    assert_eq!(reports.next(), Some(Report::Ready));
    wait_until("the command runs", || !f.processes().is_empty());
    let pid = f.processes()[0];
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    let (session, terminal, nice) = (fields[3], fields[4], fields[16]);
    assert_eq!(session, reports.supervisor().to_string());
    assert_eq!(terminal, "0");
    assert!(nice.parse::<i32>().unwrap() >= 10, "{nice}");
    let score = std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap();
    assert_eq!(score.trim(), "1000");
    drop(stop);
    reports.last();
}

//! `host-supervise`: the process between the hub and a command. It is outside the sandbox, starts
//! `host-inner`, passes on what the command prints and ends every process of it.
//!
//! The hub holds its input: closing it, also by dying, means stop. Its output carries reports to
//! the hub. The command holds neither: it gets a pipe of its own, so whatever it prints is only
//! output. No folder that a command can write is opened or entered here.

use super::ending::{self, Group, LONGEST};
use super::job::{receive, send, Job, Program};
#[cfg(target_os = "macos")]
use super::marker::Marked;
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::landlock;
use nix::sys::signal::{SigSet, Signal};
use rustix::io::Errno;
use rustix::process::{wait, WaitOptions};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, PipeReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most output in one report.
const BLOCK: usize = 64 * 1024;
/// Added to the nice value of the hub.
const LOWER_PRIORITY: i32 = 10;

/// How the shell ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

/// What the supervisor tells the hub, in this order: `Failed`, or `Ready`, any `Output` and
/// `Ended`. A stop before the start gives only `Ended`. If the reports stop without `Failed` or
/// `Ended`, the supervisor was lost, and the hub must look for the processes itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The rules hold and the command has started.
    Ready,
    /// No command ran: the name of the check, and why.
    Failed {
        check: String,
        why: String,
    },
    Output(Vec<u8>),
    /// `exit` is missing when the shell did not end by itself or could not be ended; `left` counts
    /// the processes that could not be ended.
    Ended {
        exit: Option<Exit>,
        left: usize,
    },
}

impl Report {
    fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let message = match self {
            Report::Ready => json!("ready"),
            Report::Failed { check, why } => json!({"failed": check, "why": why}),
            Report::Output(bytes) => {
                // One write: two threads write reports.
                let mut whole = Vec::new();
                send(&mut whole, &json!({"output": bytes.len()}))?;
                whole.extend_from_slice(bytes);
                return to.write_all(&whole);
            }
            Report::Ended { exit, left } => {
                let (code, signal) = match exit {
                    Some(Exit::Code(n)) => (Some(n), None),
                    Some(Exit::Signal(n)) => (None, Some(n)),
                    None => (None, None),
                };
                json!({"ended": {"code": code, "signal": signal, "left": left}})
            }
        };
        send(to, &message)
    }

    /// `None` at the end and for anything that is not a report.
    fn read(from: &mut impl BufRead) -> Option<Report> {
        let v = receive(from).ok()??;
        if v == "ready" {
            return Some(Report::Ready);
        }
        if let Some(length) = v["output"].as_u64() {
            let length = usize::try_from(length).ok().filter(|n| *n <= BLOCK)?;
            let mut bytes = vec![0; length];
            from.read_exact(&mut bytes).ok()?;
            return Some(Report::Output(bytes));
        }
        if let Some(check) = v["failed"].as_str() {
            let why = v["why"].as_str().unwrap_or_default().to_owned();
            let check = check.to_owned();
            return Some(Report::Failed { check, why });
        }
        let ended = v.get("ended")?;
        let number = |key: &str| ended[key].as_i64().and_then(|n| i32::try_from(n).ok());
        let code = number("code").map(Exit::Code);
        Some(Report::Ended {
            exit: code.or(number("signal").map(Exit::Signal)),
            left: usize::try_from(ended["left"].as_u64()?).ok()?,
        })
    }
}

/// Stops the command when it is dropped, or when the hub ends.
#[derive(Debug)]
pub struct Stop(#[allow(dead_code)] ChildStdin);

/// A check that failed, by its name, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub check: String,
    pub why: String,
}

impl Failure {
    pub fn new(check: &str, why: impl Into<String>) -> Failure {
        Failure {
            check: check.into(),
            why: why.into(),
        }
    }
}

/// The reports of one supervisor, until its last. Must be read to the end, also after a stop.
#[derive(Debug)]
pub struct Reports {
    child: Child,
    from: BufReader<ChildStdout>,
    is_over: bool,
}

impl Reports {
    /// The number of the supervisor.
    pub fn supervisor(&self) -> u32 {
        self.child.id()
    }

    /// Kills the supervisor, as an administrator or the kernel can: the command runs on.
    pub fn kill_supervisor(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.is_over = true;
    }
}

impl Iterator for Reports {
    type Item = Report;

    fn next(&mut self) -> Option<Report> {
        if self.is_over {
            return None;
        }
        let report = Report::read(&mut self.from);
        self.is_over = matches!(
            report,
            None | Some(Report::Failed { .. } | Report::Ended { .. })
        );
        if self.is_over {
            // After its last report, or without one, there is nothing more to wait for.
            if report.is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
        }
        report
    }
}

/// Starts the supervisor for `job`, with an empty environment.
pub fn start(program: &Program, job: &Job) -> io::Result<(Stop, Reports)> {
    let mut child = Command::new(&program.path)
        .args(&program.args)
        .env_clear()
        .envs(program.env.iter().map(|(k, v)| (k, v)))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(io::Error::other("the supervisor has no channel"));
    };
    // An error here means that it ended; the reports then end without a last one.
    let _ = send(&mut input, &job.to_json());
    let reports = Reports {
        child,
        from: BufReader::new(output),
        is_over: false,
    };
    Ok((Stop(input), reports))
}

/// Runs a job without a command to its end, or stops it after `longest`: a command can leave
/// more to tidy up than anybody wants to wait for.
pub fn complete(program: &Program, job: &Job, longest: Duration) -> Result<(), Failure> {
    let fail = |why: String| Failure::new("supervisor", why);
    let (stop, reports) = start(program, job).map_err(|e| fail(e.to_string()))?;
    let (done, is_done) = channel::<()>();
    std::thread::spawn(move || {
        // Ends at once when `done` is dropped.
        let _ = is_done.recv_timeout(longest);
        drop(stop);
    });
    let last = reports.last();
    drop(done);
    match last {
        Some(Report::Ended {
            exit: Some(Exit::Code(0)),
            left: 0,
        }) => Ok(()),
        Some(Report::Failed { check, why }) => Err(Failure { check, why }),
        last => Err(fail(format!("it ended with {last:?}"))),
    }
}

/// What happens around the command, each noticed by a thread of its own.
enum Event {
    /// The input was closed, or the hub does not read any more.
    Stop,
    Started,
    Failed {
        check: String,
        why: String,
    },
    Shell(Exit),
    OutputEnded,
}

/// Runs one job, from the hub's input to its last report. `inner` starts `host-inner`.
pub fn main(inner: &Program) -> i32 {
    let mut out = io::stdout();
    let failed = |check: &str, why: String| Report::Failed {
        check: check.into(),
        why,
    };
    let last = match supervise(inner, &mut out) {
        Ok(last) => last,
        Err(e) => failed("supervisor", e.to_string()),
    };
    i32::from(last.write(&mut out).and_then(|()| out.flush()).is_err())
}

/// Returns the last report.
fn supervise(inner: &Program, out: &mut io::Stdout) -> io::Result<Report> {
    let mut input = BufReader::new(io::stdin());
    let job = receive(&mut input)?.and_then(|v| Job::from_json(&v));
    let mut job = job.ok_or_else(|| io::Error::other("the job cannot be read"))?;
    job.targets.supervisor = std::process::id();
    stand_alone()?;
    // A rule for one of these files fits only as long as the kernel keeps it.
    #[cfg(target_os = "linux")]
    let _held = landlock::hold_proc();

    let (events, happened) = channel();
    watch_input(input, events.clone());
    let (output, their_output) = io::pipe()?;
    let their_error = their_output.try_clone()?;
    let (shell, reports) = inner.start_inner(&job, their_output.into(), their_error.into())?;
    let no_child_left = Arc::new(AtomicBool::new(false));
    collect(shell.id() as i32, events.clone(), no_child_left.clone());
    watch_start(reports, events.clone());

    let (mut exit, mut output_ended) = (None, false);
    let is_started = loop {
        match happened.recv() {
            Ok(Event::Shell(e)) => exit = Some(e),
            Ok(Event::Started) => break true,
            Ok(Event::Failed { check, why }) => {
                end_all(no_child_left, &job);
                return Ok(Report::Failed { check, why });
            }
            Ok(Event::Stop | Event::OutputEnded) | Err(_) => break false,
        }
    };
    if is_started {
        // The output is read only from here on, so nothing of it can come before the report.
        Report::Ready.write(out)?;
        out.flush()?;
        pass_on(output, events);
        while exit.is_none() {
            match happened.recv() {
                Ok(Event::Shell(e)) => exit = Some(e),
                Ok(Event::Stop) | Err(_) => break,
                // A command may close its output and go on.
                Ok(Event::OutputEnded) => output_ended = true,
                Ok(Event::Started | Event::Failed { .. }) => {}
            }
        }
    }
    let left = end_all(no_child_left, &job);
    if is_started && left == 0 && !output_ended {
        wait_for_output(&happened, &mut exit);
    }
    Ok(Report::Ended { exit, left })
}

/// A session of its own without a terminal, the parent of every orphan of the command, and a low
/// priority. Signals that ask a service to end are left to the hub, which closes the input. The
/// command does not inherit that.
fn stand_alone() -> io::Result<()> {
    nix::unistd::setsid()?;
    #[cfg(target_os = "linux")]
    nix::sys::prctl::set_child_subreaper(true)?;
    SigSet::from_iter([Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP]).thread_block()?;
    rustix::process::nice(LOWER_PRIORITY)?;
    Ok(())
}

fn watch_input(mut input: BufReader<io::Stdin>, events: Sender<Event>) {
    std::thread::spawn(move || {
        // Nothing more is expected on it, only its end.
        let _ = io::copy(&mut input, &mut io::sink());
        let _ = events.send(Event::Stop);
    });
}

/// The channel closes when the shell starts. So `ready` and then the end is a start; a report
/// after `ready` says that the shell could not be started; anything else is a failed check.
fn watch_start(mut from: BufReader<UnixStream>, events: Sender<Event>) {
    std::thread::spawn(move || {
        let first = receive(&mut from);
        let second = receive(&mut from);
        let _ = events.send(match (first, second) {
            (Ok(Some(v)), Ok(None)) if v == "ready" => Event::Started,
            (Ok(Some(v)), Ok(Some(problem))) if v == "ready" => failure(&problem),
            (Ok(Some(problem)), _) => failure(&problem),
            _ => failure(&Value::Null),
        });
    });
}

fn failure(v: &Value) -> Event {
    let text = |key: &str, other: &str| v[key].as_str().unwrap_or(other).to_owned();
    Event::Failed {
        check: text("failed", "start"),
        why: text("why", "the check ended without an answer"),
    }
}

/// Collects every process that ends. No child left means that no descendant is left either: all
/// orphans become children of this process before their parent can be collected.
fn collect(shell: i32, events: Sender<Event>, no_child_left: Arc<AtomicBool>) {
    // Also children that do not announce their end with `SIGCHLD`.
    #[cfg(target_os = "linux")]
    let all = WaitOptions::from_bits_retain(nix::libc::__WALL as u32);
    #[cfg(target_os = "macos")]
    let all = WaitOptions::empty();
    std::thread::spawn(move || loop {
        let (pid, status) = match wait(all) {
            Ok(Some(ended)) => ended,
            Ok(None) | Err(Errno::INTR) => continue,
            Err(_) => {
                no_child_left.store(true, Ordering::SeqCst);
                return;
            }
        };
        // Not with the names of `nix`: it has none for a real-time signal.
        let code = status.exit_status().map(Exit::Code);
        let exit = code.or(status.terminating_signal().map(Exit::Signal));
        if let Some(exit) = exit.filter(|_| pid.as_raw_nonzero().get() == shell) {
            let _ = events.send(Event::Shell(exit));
        }
    });
}

fn pass_on(mut output: PipeReader, events: Sender<Event>) {
    std::thread::spawn(move || {
        let mut block = vec![0; BLOCK];
        let mut out = io::stdout();
        loop {
            let read = match output.read(&mut block) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let report = Report::Output(block[..read].to_vec());
            if report.write(&mut out).and_then(|()| out.flush()).is_err() {
                let _ = events.send(Event::Stop);
                return;
            }
        }
        let _ = events.send(Event::OutputEnded);
    });
}

/// What the command printed last is still in the pipe. It ends because no process holds it.
fn wait_for_output(happened: &Receiver<Event>, exit: &mut Option<Exit>) {
    let until = Instant::now() + LONGEST;
    loop {
        let rest = until.saturating_duration_since(Instant::now());
        match happened.recv_timeout(rest) {
            Ok(Event::Shell(e)) => *exit = Some(e),
            Ok(Event::OutputEnded) | Err(RecvTimeoutError::Timeout) => return,
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Ends all descendants and returns how many are left.
fn end_all(no_child_left: Arc<AtomicBool>, job: &Job) -> usize {
    let all = Descendants {
        no_child_left,
        #[cfg(target_os = "macos")]
        marked: Marked(job.marker),
    };
    #[cfg(target_os = "linux")]
    let _ = job;
    ending::end(&all, LONGEST).len()
}

/// All processes below this one. On macOS an orphan becomes a child of `launchd` and not of this
/// one, so there also all processes in the sandbox of the action.
struct Descendants {
    no_child_left: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    marked: Marked,
}

impl Group for Descendants {
    fn members(&self) -> Vec<i32> {
        let mut all = ending::all();
        all.retain(|pid| self.holds(*pid));
        all
    }

    fn holds(&self, pid: i32) -> bool {
        #[cfg(target_os = "macos")]
        if self.marked.holds(pid) && ending::parent(pid).is_some() {
            return true;
        }
        let me = std::process::id() as i32;
        let mut at = pid;
        // A chain that changes while it is read could be endless.
        for _ in 0..10_000 {
            match ending::parent(at) {
                Some(parent) if parent == me => return true,
                Some(parent) if parent > 1 => at = parent,
                _ => return false,
            }
        }
        false
    }

    #[cfg(target_os = "macos")]
    fn is_over(&self) -> bool {
        // Both: the children are collected, and three looks find nobody.
        self.no_child_left.load(Ordering::SeqCst) && self.marked.is_over()
    }

    #[cfg(target_os = "linux")]
    fn is_over(&self) -> bool {
        std::thread::sleep(Duration::from_millis(5));
        self.no_child_left.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_survives_the_way_to_the_hub() {
        let forged = b"{\"ended\":{\"code\":0,\"left\":0}}\n\"ready\"\n".to_vec();
        let all = [
            Report::Ready,
            Report::Output(forged),
            Report::Output(Vec::new()),
            Report::Failed {
                check: "sockets".into(),
                why: "\"it\"\nwas possible".into(),
            },
            Report::Ended {
                exit: Some(Exit::Code(3)),
                left: 0,
            },
            Report::Ended {
                exit: Some(Exit::Signal(9)),
                left: 2,
            },
            Report::Ended {
                exit: None,
                left: 1,
            },
        ];
        let mut line = Vec::new();
        for report in &all {
            report.write(&mut line).unwrap();
        }
        let mut from = line.as_slice();
        for report in all {
            assert_eq!(Report::read(&mut from), Some(report));
        }
        assert_eq!(Report::read(&mut from), None);
    }

    #[test]
    fn report_that_is_cut_or_too_long_is_none() {
        for text in ["{\"output\":5}\nabc", "{\"output\":65537}\n", "{}\n", "x\n"] {
            assert_eq!(Report::read(&mut text.as_bytes()), None, "{text}");
        }
    }
}

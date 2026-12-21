//! Settings → Admin → Tools: the versions of the tools runner sessions use, and one fixed
//! action, updating the Rust toolchain through `rustup`. Commands come only from `&'static` data
//! (no request data, no shell); one install job runs at a time, each step under a time limit,
//! and only the last 16 KiB of its output is kept. Processes run behind the [`CommandRunner`]
//! port so the rules are tested with a fake.

use crate::audit::{self, Scope, Via};
use crate::spawn::Tools;
use crate::{runner, util};
use serde_json::{json, Value};
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The time `<tool> --version` may take.
const VERSION_LIMIT: Duration = Duration::from_secs(5);
/// The time one install step may take before it is killed.
const STEP_LIMIT: Duration = Duration::from_secs(600);
/// The output kept per stream and per step: its last 16 KiB.
pub const TAIL_MAX: usize = 16 * 1024;
/// A version line is cut to this many characters.
const VERSION_MAX: usize = 200;
/// The hint of a tool that only an image rebuild changes.
pub const IMAGE_HINT: &str = "Comes with the image. Change it in deploy/Dockerfile and rebuild.";
/// The hint of the Rust tools when `rustup` is missing, so there is nothing to update with.
pub const RUSTUP_MISSING_HINT: &str =
    "rustup is not installed here. Change it in deploy/Dockerfile and rebuild.";

/// The tools the page lists, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolId {
    Gh,
    Claude,
    Node,
    Npm,
    Rustc,
    Cargo,
}

pub const TOOLS: [ToolId; 6] = [
    ToolId::Gh,
    ToolId::Claude,
    ToolId::Node,
    ToolId::Npm,
    ToolId::Rustc,
    ToolId::Cargo,
];

impl ToolId {
    pub fn as_str(self) -> &'static str {
        match self {
            ToolId::Gh => "gh",
            ToolId::Claude => "claude",
            ToolId::Node => "node",
            ToolId::Npm => "npm",
            ToolId::Rustc => "rustc",
            ToolId::Cargo => "cargo",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolId::Gh => "GitHub CLI",
            ToolId::Claude => "Claude Code",
            ToolId::Node => "Node.js",
            ToolId::Npm => "npm",
            ToolId::Rustc => "Rust (rustc)",
            ToolId::Cargo => "Cargo",
        }
    }
}

/// A command with a fixed argv: nothing in it comes from a request.
#[derive(Debug, PartialEq, Eq)]
pub struct FixedCommand {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

const RUST_STABLE_STEPS: [FixedCommand; 2] = [
    FixedCommand {
        program: "rustup",
        args: &[
            "toolchain",
            "install",
            "stable",
            "--profile",
            "minimal",
            "--component",
            "clippy",
            "--component",
            "rustfmt",
            "--target",
            "wasm32-unknown-unknown",
        ],
    },
    FixedCommand {
        program: "rustup",
        args: &["default", "stable"],
    },
];

/// The allowlist of install actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    RustStable,
}

impl Action {
    /// The action named `wire` exactly; anything else is `None`.
    pub fn parse(wire: &str) -> Option<Action> {
        match wire {
            "rust-stable" => Some(Action::RustStable),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Action::RustStable => "rust-stable",
        }
    }

    pub fn steps(self) -> &'static [FixedCommand] {
        match self {
            Action::RustStable => &RUST_STABLE_STEPS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Version {
    Installed(String),
    NotInstalled,
    Failed(String),
}

impl Version {
    /// The version line, or what stands in for it (`not installed`, the error).
    fn text(&self) -> String {
        match self {
            Version::Installed(v) | Version::Failed(v) => v.clone(),
            Version::NotInstalled => "not installed".into(),
        }
    }
}

/// Whether the page may update a tool, and with which action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manage {
    Managed(Action),
    ReadOnly(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolStatus {
    pub id: ToolId,
    pub label: &'static str,
    pub path: String,
    pub version: Version,
    pub manage: Manage,
}

impl ToolStatus {
    pub fn to_json(&self) -> Value {
        let (status, version, error) = match &self.version {
            Version::Installed(v) => ("installed", Some(v.as_str()), None),
            Version::NotInstalled => ("not_installed", None, None),
            Version::Failed(e) => ("failed", None, Some(e.as_str())),
        };
        let (managed, action, hint) = match self.manage {
            Manage::Managed(a) => (true, Some(a.as_str()), None),
            Manage::ReadOnly(h) => (false, None, Some(h)),
        };
        json!({"id": self.id.as_str(), "label": self.label, "path": self.path, "version": version,
            "status": status, "error": error, "managed": managed, "action": action, "hint": hint})
    }
}

/// Where the tools are: `gh` and `claude` as the runner resolves them, the rest on `PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bins {
    pub gh: PathBuf,
    pub claude: PathBuf,
}

impl Bins {
    pub fn from_tools(tools: &Tools) -> Bins {
        Bins {
            gh: tools.gh.clone(),
            claude: tools.claude.clone(),
        }
    }

    fn program(&self, id: ToolId) -> PathBuf {
        match id {
            ToolId::Gh => self.gh.clone(),
            ToolId::Claude => self.claude.clone(),
            other => PathBuf::from(other.as_str()),
        }
    }
}

/// How a command ended. `stdout`/`stderr` hold their last [`TAIL_MAX`] bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutput {
    Exited {
        code: i32,
        stdout: String,
        stderr: String,
    },
    NotFound,
    TimedOut,
    SpawnFailed(String),
}

/// Runs one program with its args (never through a shell), killed after `limit`.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &Path, args: &[&str], limit: Duration) -> CommandOutput;
}

/// Appends `chunk` to `buf`, keeping only its last `max` bytes.
fn keep_tail(buf: &mut Vec<u8>, chunk: &[u8], max: usize) {
    buf.extend_from_slice(chunk);
    if buf.len() > max {
        buf.drain(..buf.len() - max);
    }
}

/// The last `max` bytes of `text` at most, cut on a character boundary.
fn tail_text(text: &str, max: usize) -> String {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// The process adapter: `std::process`, stdin closed, piped readers on threads (a full pipe
/// never stalls the child), a `try_wait` poll, and kill plus wait on timeout. The environment is
/// the server's own.
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &Path, args: &[&str], limit: Duration) -> CommandOutput {
        let spawned = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return CommandOutput::NotFound,
            Err(e) => return CommandOutput::SpawnFailed(e.to_string()),
        };
        let reader = |r: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut tail = Vec::new();
                if let Some(mut r) = r {
                    let mut chunk = [0u8; 8192];
                    while let Ok(n) = r.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        keep_tail(&mut tail, &chunk[..n], TAIL_MAX);
                    }
                }
                String::from_utf8_lossy(&tail).into_owned()
            })
        };
        let out = reader(
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );
        let err = reader(
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() >= limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    // The readers end when the pipes close; a grandchild holding them is not
                    // waited for.
                    return CommandOutput::TimedOut;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    let _ = child.kill();
                    return CommandOutput::SpawnFailed(e.to_string());
                }
            }
        };
        CommandOutput::Exited {
            code: status.code().unwrap_or(-1),
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
        }
    }
}

fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| !l.is_empty())
}

/// `<program> --version`, read as a version.
fn version_of(runner: &dyn CommandRunner, program: &Path) -> Version {
    match runner.run(program, &["--version"], VERSION_LIMIT) {
        CommandOutput::Exited {
            code: 0, stdout, ..
        } => match first_line(&stdout) {
            Some(line) => Version::Installed(line.chars().take(VERSION_MAX).collect()),
            None => Version::Failed("no version output".into()),
        },
        CommandOutput::Exited { code, stderr, .. } => Version::Failed(
            first_line(&stderr).map_or_else(|| format!("exit {code}"), str::to_owned),
        ),
        CommandOutput::NotFound => Version::NotInstalled,
        CommandOutput::TimedOut => {
            Version::Failed(format!("timed out after {} s", VERSION_LIMIT.as_secs()))
        }
        CommandOutput::SpawnFailed(e) => Version::Failed(e),
    }
}

/// Whether `rustup` runs, so the Rust toolchain can be updated.
fn rustup_present(runner: &dyn CommandRunner) -> bool {
    matches!(
        runner.run(Path::new("rustup"), &["--version"], VERSION_LIMIT),
        CommandOutput::Exited { code: 0, .. }
    )
}

/// The version of every tool in [`TOOLS`] order, read in parallel.
pub fn versions(runner: &dyn CommandRunner, bins: &Bins) -> Vec<ToolStatus> {
    std::thread::scope(|s| {
        let rustup = s.spawn(|| rustup_present(runner));
        let reads: Vec<_> = TOOLS
            .iter()
            .map(|&id| {
                let program = bins.program(id);
                s.spawn(move || (id, version_of(runner, &program), program))
            })
            .collect();
        let rust_manage = if rustup.join().unwrap_or(false) {
            Manage::Managed(Action::RustStable)
        } else {
            Manage::ReadOnly(RUSTUP_MISSING_HINT)
        };
        reads
            .into_iter()
            .zip(TOOLS)
            .map(|(read, id)| {
                let (id, version, program) = read.join().unwrap_or_else(|_| {
                    (
                        id,
                        Version::Failed("version read failed".into()),
                        bins.program(id),
                    )
                });
                let manage = match id {
                    ToolId::Rustc | ToolId::Cargo => rust_manage,
                    _ => Manage::ReadOnly(IMAGE_HINT),
                };
                ToolStatus {
                    id,
                    label: id.label(),
                    path: program.display().to_string(),
                    version,
                    manage,
                }
            })
            .collect()
    })
}

/// The install job, one at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    Idle,
    Running {
        action: Action,
        started_at: String,
        step: usize,
    },
    Succeeded {
        action: Action,
        finished_at: String,
        output_tail: String,
        before: String,
        after: String,
    },
    Failed {
        action: Action,
        finished_at: String,
        step: usize,
        exit: Option<i32>,
        error: String,
        output_tail: String,
    },
}

impl Job {
    pub fn to_json(&self) -> Value {
        match self {
            Job::Idle => json!({"state": "idle"}),
            Job::Running {
                action,
                started_at,
                step,
            } => json!({"state": "running", "action": action.as_str(), "started_at": started_at,
                "step": step, "steps": action.steps().len()}),
            Job::Succeeded {
                action,
                finished_at,
                output_tail,
                before,
                after,
            } => {
                json!({"state": "succeeded", "action": action.as_str(), "finished_at": finished_at,
                "output_tail": output_tail, "before": before, "after": after})
            }
            Job::Failed {
                action,
                finished_at,
                step,
                exit,
                error,
                output_tail,
            } => json!({"state": "failed", "action": action.as_str(), "finished_at": finished_at,
                "step": step, "exit": exit, "error": error, "output_tail": output_tail}),
        }
    }
}

/// Runs `action`'s steps in order, stopping at the first failure; `rustc --version` is read
/// before and after. Returns `Succeeded` or `Failed`.
pub fn run_action(runner: &dyn CommandRunner, action: Action) -> Job {
    perform(runner, action, &|_| {}).1
}

/// [`run_action`], telling `on_step` the step (from 1) it starts, and returning the version
/// read before it too (for the audit).
fn perform(runner: &dyn CommandRunner, action: Action, on_step: &dyn Fn(usize)) -> (String, Job) {
    let rustc = |r: &dyn CommandRunner| version_of(r, Path::new("rustc")).text();
    let before = rustc(runner);
    let mut output = String::new();
    for (i, cmd) in action.steps().iter().enumerate() {
        let step = i + 1;
        on_step(step);
        let failed = |exit: Option<i32>, error: String, output_tail: String| Job::Failed {
            action,
            finished_at: util::now_iso(),
            step,
            exit,
            error,
            output_tail,
        };
        match runner.run(Path::new(cmd.program), cmd.args, STEP_LIMIT) {
            CommandOutput::Exited {
                code: 0,
                stdout,
                stderr,
            } => {
                output = tail_text(&format!("{output}{stdout}{stderr}"), TAIL_MAX);
            }
            CommandOutput::Exited {
                code,
                stdout,
                stderr,
            } => {
                let error = first_line(&stderr)
                    .map_or_else(|| format!("{} exited {code}", cmd.program), str::to_owned);
                let tail = tail_text(&format!("{stdout}{stderr}"), TAIL_MAX);
                return (before, failed(Some(code), error, tail));
            }
            CommandOutput::TimedOut => {
                let error = format!("timed out after {} s", STEP_LIMIT.as_secs());
                return (before, failed(None, error, String::new()));
            }
            CommandOutput::NotFound => {
                let error = format!("{} not found", cmd.program);
                return (before, failed(None, error, String::new()));
            }
            CommandOutput::SpawnFailed(e) => return (before, failed(None, e, String::new())),
        }
    }
    let after = rustc(runner);
    let job = Job::Succeeded {
        action,
        finished_at: util::now_iso(),
        output_tail: output,
        before: before.clone(),
        after,
    };
    (before, job)
}

/// The install job of one server: its state and the runner its steps use.
pub struct Toolbox {
    runner: Arc<dyn CommandRunner>,
    job: Mutex<Job>,
}

impl Toolbox {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Toolbox {
        Toolbox {
            runner,
            job: Mutex::new(Job::Idle),
        }
    }

    pub fn job(&self) -> Job {
        self.job
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_job(&self, job: Job) {
        *self.job.lock().unwrap_or_else(PoisonError::into_inner) = job;
    }

    /// The tool versions, through this toolbox's runner.
    pub fn versions(&self, bins: &Bins) -> Vec<ToolStatus> {
        versions(self.runner.as_ref(), bins)
    }

    /// Starts `action` on a background thread and returns the `Running` job. Refused (409)
    /// while a job runs (`install_running`), while any runner session of `hub` runs
    /// (`sessions_running`), and without `rustup` (`not_managed`). The `rustup` probe runs
    /// outside the job lock, so reading the job never waits on it. The finished job is written
    /// to the hub's settings audit (`tools`, `rust`: the version before and after, or the error).
    /// If the install thread panics, the job ends `Failed` rather than staying `Running`.
    pub fn start(self: &Arc<Self>, hub: &Path, action: Action) -> Result<Job, (u16, &'static str)> {
        {
            let job = self.job.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*job, Job::Running { .. }) {
                return Err((409, "install_running"));
            }
        }
        if runner::all(hub).iter().any(|(_, r)| r.state == "running") {
            return Err((409, "sessions_running"));
        }
        if !rustup_present(self.runner.as_ref()) {
            return Err((409, "not_managed"));
        }
        let mut job = self.job.lock().unwrap_or_else(PoisonError::into_inner);
        // Another start may have won the race while `rustup` was probed.
        if matches!(*job, Job::Running { .. }) {
            return Err((409, "install_running"));
        }
        let started_at = util::now_iso();
        *job = Job::Running {
            action,
            started_at: started_at.clone(),
            step: 1,
        };
        let running = job.clone();
        drop(job);
        let (this, hub) = (Arc::clone(self), hub.to_owned());
        std::thread::spawn(move || {
            let current = AtomicUsize::new(1);
            let on_step = |step| {
                current.store(step, Ordering::Relaxed);
                this.set_job(Job::Running {
                    action,
                    started_at: started_at.clone(),
                    step,
                })
            };
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                perform(this.runner.as_ref(), action, &on_step)
            }));
            let (before, done) = outcome.unwrap_or_else(|_| {
                let failed = Job::Failed {
                    action,
                    finished_at: util::now_iso(),
                    step: current.load(Ordering::Relaxed),
                    exit: None,
                    error: "the install stopped unexpectedly".into(),
                    output_tail: String::new(),
                };
                (String::new(), failed)
            });
            let after = match &done {
                Job::Succeeded { after, .. } => after.clone(),
                Job::Failed { error, .. } => format!("failed: {error}"),
                _ => String::new(),
            };
            audit::record(
                Scope::Hub(&hub),
                "tools",
                &[("rust".into(), json!(before), json!(after))],
                Via::Board,
            );
            this.set_job(done);
        });
        Ok(running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::mpsc;

    /// A scripted [`CommandRunner`]: per `program args…` line, the outputs to return in turn
    /// (the last one repeats); an unscripted command is `NotFound`. Every call is logged. With
    /// a gate, the first step of an install waits until the gate opens.
    #[derive(Default)]
    pub(crate) struct FakeRunner {
        script: Mutex<HashMap<String, Vec<CommandOutput>>>,
        pub(crate) calls: Mutex<Vec<String>>,
        gate: Mutex<Option<mpsc::Receiver<()>>>,
    }

    pub(crate) fn exited(code: i32, stdout: &str, stderr: &str) -> CommandOutput {
        CommandOutput::Exited {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    impl FakeRunner {
        pub(crate) fn with(self, line: &str, outputs: Vec<CommandOutput>) -> Self {
            self.script.lock().unwrap().insert(line.into(), outputs);
            self
        }

        /// A runner where `rustup` and both steps succeed and `rustc` moves from 1.100 to 1.101.
        pub(crate) fn rust_ok() -> Self {
            FakeRunner::default()
                .with("rustup --version", vec![exited(0, "rustup 1.28.2", "")])
                .with(
                    "rustc --version",
                    vec![
                        exited(0, "rustc 1.100.0\n", ""),
                        exited(0, "rustc 1.101.0\n", ""),
                    ],
                )
                .with(&install_line(), vec![exited(0, "installed", "")])
                .with("rustup default stable", vec![exited(0, "default set", "")])
        }

        fn gated(self) -> (Self, mpsc::Sender<()>) {
            let (tx, rx) = mpsc::channel();
            *self.gate.lock().unwrap() = Some(rx);
            (self, tx)
        }

        pub(crate) fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &Path, args: &[&str], _limit: Duration) -> CommandOutput {
            let line = std::iter::once(program.display().to_string())
                .chain(args.iter().map(|a| (*a).to_owned()))
                .collect::<Vec<_>>()
                .join(" ");
            self.calls.lock().unwrap().push(line.clone());
            if line == install_line() {
                if let Some(gate) = self.gate.lock().unwrap().take() {
                    let _ = gate.recv();
                }
            }
            let mut script = self.script.lock().unwrap();
            match script.get_mut(&line) {
                Some(outs) if outs.len() > 1 => outs.remove(0),
                Some(outs) => outs[0].clone(),
                None => CommandOutput::NotFound,
            }
        }
    }

    fn install_line() -> String {
        let s = &Action::RustStable.steps()[0];
        format!("{} {}", s.program, s.args.join(" "))
    }

    fn bins() -> Bins {
        Bins {
            gh: PathBuf::from("/usr/bin/gh"),
            claude: PathBuf::from("/opt/claude/bin/claude"),
        }
    }

    /// AC-C5 (R10): only the exact wire name parses.
    #[test]
    fn action_parse_accepts_only_rust_stable() {
        assert_eq!(Action::parse("rust-stable"), Some(Action::RustStable));
        for wire in [
            "",
            "rust",
            "rust-stable; rm -rf /",
            "RUST-STABLE",
            "gh",
            " rust-stable",
        ] {
            assert_eq!(Action::parse(wire), None, "{wire}");
        }
        assert_eq!(Action::RustStable.as_str(), "rust-stable");
    }

    /// R10: the steps are fixed argv lists run by `rustup` itself, never a shell.
    #[test]
    fn action_rust_stable_steps_are_fixed_argv() {
        let steps = Action::RustStable.steps();
        assert_eq!(
            steps,
            [
                FixedCommand {
                    program: "rustup",
                    args: &[
                        "toolchain",
                        "install",
                        "stable",
                        "--profile",
                        "minimal",
                        "--component",
                        "clippy",
                        "--component",
                        "rustfmt",
                        "--target",
                        "wasm32-unknown-unknown"
                    ]
                },
                FixedCommand {
                    program: "rustup",
                    args: &["default", "stable"]
                }
            ]
        );
    }

    /// AC-C12 (R14): a program that does not exist is `NotFound`, on every OS.
    #[test]
    fn system_runner_missing_program_is_not_found() {
        let out = SystemRunner.run(
            Path::new("definitely-not-a-tool-xyz"),
            &["--version"],
            Duration::from_secs(1),
        );
        assert_eq!(out, CommandOutput::NotFound);
    }

    /// R11, R14: the bounded tail keeps the newest bytes only.
    #[test]
    fn tail_buffer_keeps_last_16_kib() {
        let mut buf = Vec::new();
        for i in 0..40u8 {
            keep_tail(&mut buf, &[i; 1024], TAIL_MAX);
        }
        assert_eq!(buf.len(), TAIL_MAX);
        assert_eq!((buf[0], buf[TAIL_MAX - 1]), (24, 39));
        let text = format!("é{}", "x".repeat(TAIL_MAX - 1));
        let tail = tail_text(&text, TAIL_MAX);
        assert!(
            tail.len() <= TAIL_MAX && tail.chars().all(|c| c == 'x'),
            "{}",
            tail.len()
        );
    }

    /// AC-C1 (R9; signal 3): each outcome maps to its version, `gh` and `claude` run from the
    /// runner's paths, and nothing but `--version` runs, never through a shell.
    #[test]
    fn versions_maps_each_outcome() {
        let fake = FakeRunner::default()
            .with(
                "/usr/bin/gh --version",
                vec![exited(0, "gh version 2.83.0 (2025-01-01)\nhttps://x\n", "")],
            )
            .with(
                "/opt/claude/bin/claude --version",
                vec![exited(0, "2.1.0 (Claude Code)\n", "")],
            )
            .with("npm --version", vec![exited(1, "", "npm ERR! boom\nmore")])
            .with(
                "rustc --version",
                vec![exited(0, "rustc 1.100.0 (abc 2026-01-01)\n", "")],
            )
            .with("cargo --version", vec![CommandOutput::TimedOut])
            .with("rustup --version", vec![exited(0, "rustup 1.28.2", "")]);
        let got: Vec<(ToolId, Version)> = versions(&fake, &bins())
            .into_iter()
            .map(|t| (t.id, t.version))
            .collect();
        assert_eq!(
            got,
            [
                (
                    ToolId::Gh,
                    Version::Installed("gh version 2.83.0 (2025-01-01)".into())
                ),
                (
                    ToolId::Claude,
                    Version::Installed("2.1.0 (Claude Code)".into())
                ),
                (ToolId::Node, Version::NotInstalled),
                (ToolId::Npm, Version::Failed("npm ERR! boom".into())),
                (
                    ToolId::Rustc,
                    Version::Installed("rustc 1.100.0 (abc 2026-01-01)".into())
                ),
                (ToolId::Cargo, Version::Failed("timed out after 5 s".into())),
            ]
        );
        let calls = fake.calls();
        assert!(
            calls.contains(&"/usr/bin/gh --version".to_owned()),
            "{calls:?}"
        );
        assert!(
            calls.contains(&"/opt/claude/bin/claude --version".to_owned()),
            "{calls:?}"
        );
        for call in &calls {
            let mut words = call.split(' ');
            let program = words.next().unwrap();
            assert!(!["sh", "bash"].contains(&program), "{call}");
            assert_eq!(words.collect::<Vec<_>>(), ["--version"], "{call}");
        }
    }

    /// R10, R13: with `rustup`, Rust is managed; other tools carry the image hint.
    #[test]
    fn versions_with_rustup_manages_rust_only() {
        let fake = FakeRunner::default().with("rustup --version", vec![exited(0, "rustup", "")]);
        for t in versions(&fake, &bins()) {
            let want = match t.id {
                ToolId::Rustc | ToolId::Cargo => Manage::Managed(Action::RustStable),
                _ => Manage::ReadOnly(IMAGE_HINT),
            };
            assert_eq!(t.manage, want, "{:?}", t.id);
        }
    }

    /// Without `rustup`, no tool is managed.
    #[test]
    fn versions_without_rustup_marks_rust_read_only() {
        let statuses = versions(&FakeRunner::default(), &bins());
        for t in statuses
            .iter()
            .filter(|t| matches!(t.id, ToolId::Rustc | ToolId::Cargo))
        {
            assert_eq!(t.manage, Manage::ReadOnly(RUSTUP_MISSING_HINT));
            let j = t.to_json();
            assert_eq!((&j["managed"], &j["action"]), (&json!(false), &Value::Null));
        }
    }

    /// AC-C3 (R10, R11; signal 4): the two steps run in order between the two version reads.
    #[test]
    fn run_action_rust_stable_succeeds_and_reports_versions() {
        let fake = FakeRunner::rust_ok();
        let job = run_action(&fake, Action::RustStable);
        let Job::Succeeded { before, after, .. } = &job else {
            panic!("{job:?}");
        };
        assert_eq!(
            (before.as_str(), after.as_str()),
            ("rustc 1.100.0", "rustc 1.101.0")
        );
        assert_eq!(
            fake.calls(),
            [
                "rustc --version".to_owned(),
                install_line(),
                "rustup default stable".to_owned(),
                "rustc --version".to_owned()
            ]
        );
    }

    /// AC-C4 (R11): a failed install step stops the job with its exit, the first stderr line
    /// and a bounded output tail; `rustup default` never runs.
    #[test]
    fn run_action_install_fails_stops_and_bounds_tail() {
        let noise = "x".repeat(40 * 1024);
        let fake = FakeRunner::rust_ok().with(
            &install_line(),
            vec![exited(1, &noise, "error: could not download file\nmore")],
        );
        let job = run_action(&fake, Action::RustStable);
        let Job::Failed {
            step,
            exit,
            error,
            output_tail,
            ..
        } = &job
        else {
            panic!("{job:?}");
        };
        assert_eq!(
            (*step, *exit, error.as_str()),
            (1, Some(1), "error: could not download file")
        );
        assert!(output_tail.len() <= TAIL_MAX, "{}", output_tail.len());
        assert!(output_tail.ends_with("more"));
        assert!(!fake.calls().contains(&"rustup default stable".to_owned()));
    }

    /// AC-C4 (R11): a step past its limit fails with the limit in its error.
    #[test]
    fn run_action_timed_out_step_reports_600_s() {
        let fake = FakeRunner::rust_ok().with(&install_line(), vec![CommandOutput::TimedOut]);
        let job = run_action(&fake, Action::RustStable);
        assert!(
            matches!(&job, Job::Failed { step: 1, exit: None, error, .. } if error == "timed out after 600 s"),
            "{job:?}"
        );
    }

    /// A fresh initialized hub in its own temp dir.
    fn hub(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-toolbox-{name}-{}", util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let hub = d.join("hub");
        crate::hub::init(&d.join("home"), &hub, Some("Hub")).unwrap();
        hub
    }

    /// Waits (at most 5 s) until the job is no longer `Running`.
    fn finished(tb: &Toolbox) -> Job {
        let t = Instant::now();
        loop {
            let job = tb.job();
            if !matches!(job, Job::Running { .. }) {
                return job;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "job still running");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// AC-C7 (R11): a second start while a job runs is refused.
    #[test]
    fn start_while_running_is_install_running() {
        let h = hub("running");
        let (fake, open) = FakeRunner::rust_ok().gated();
        let tb = Arc::new(Toolbox::new(Arc::new(fake)));
        let first = tb.start(&h, Action::RustStable).unwrap();
        assert!(matches!(first, Job::Running { step: 1, .. }), "{first:?}");
        assert_eq!(
            tb.start(&h, Action::RustStable),
            Err((409, "install_running"))
        );
        open.send(()).unwrap();
        assert!(matches!(finished(&tb), Job::Succeeded { .. }));
    }

    /// AC-C7 (R11): a running runner session refuses the start, and no command runs.
    #[test]
    fn start_with_running_session_is_sessions_running_and_runs_nothing() {
        let h = hub("sessions");
        let id = crate::intent::start(&h, "cli", "Busy", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        runner::enqueue(&h, &id, 1).unwrap();
        runner::update(&h, &id, |cur| -> Result<runner::Run, ()> {
            let mut r = cur.ok_or(())?;
            r.state = "running".into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let fake = Arc::new(FakeRunner::rust_ok());
        let tb = Arc::new(Toolbox::new(fake.clone()));
        assert_eq!(
            tb.start(&h, Action::RustStable),
            Err((409, "sessions_running"))
        );
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
        assert_eq!(tb.job(), Job::Idle);
    }

    /// Without `rustup` there is nothing to update with.
    #[test]
    fn start_without_rustup_is_not_managed() {
        let h = hub("no-rustup");
        let tb = Arc::new(Toolbox::new(Arc::new(FakeRunner::default())));
        assert_eq!(tb.start(&h, Action::RustStable), Err((409, "not_managed")));
        assert_eq!(tb.job(), Job::Idle);
    }

    /// A runner whose `rustup` works but whose install step panics.
    struct PanicRunner;

    impl CommandRunner for PanicRunner {
        fn run(&self, program: &Path, args: &[&str], _limit: Duration) -> CommandOutput {
            match (program.to_str(), args) {
                (Some("rustup"), ["--version"]) => exited(0, "rustup 1.28.2", ""),
                (Some("rustc"), ["--version"]) => exited(0, "rustc 1.100.0\n", ""),
                _ => panic!("install step blew up"),
            }
        }
    }

    /// A panicking install thread ends the job `Failed` at its step, never stuck `Running`.
    #[test]
    fn start_install_thread_panic_ends_failed() {
        let h = hub("panic");
        let tb = Arc::new(Toolbox::new(Arc::new(PanicRunner)));
        tb.start(&h, Action::RustStable).unwrap();
        let job = finished(&tb);
        assert!(
            matches!(&job, Job::Failed { step: 1, exit: None, error, .. }
                if error == "the install stopped unexpectedly"),
            "{job:?}"
        );
    }

    /// AC-C8 (R11): a finished job leaves one `tools` row in the hub's settings audit.
    #[test]
    fn finished_job_writes_one_tools_audit_row() {
        let h = hub("audit");
        let tb = Arc::new(Toolbox::new(Arc::new(FakeRunner::rust_ok())));
        tb.start(&h, Action::RustStable).unwrap();
        assert!(matches!(finished(&tb), Job::Succeeded { .. }));
        // The audit row is written before the job leaves `Running`.
        let rows = audit::tail(Scope::Hub(&h), "settings", 5);
        let tools: Vec<&Value> = rows.iter().filter(|r| r["group"] == "tools").collect();
        assert_eq!(tools.len(), 1, "{rows:?}");
        let r = tools[0];
        assert_eq!(
            (&r["key"], &r["old"], &r["new"], &r["via"]),
            (
                &json!("rust"),
                &json!("rustc 1.100.0"),
                &json!("rustc 1.101.0"),
                &json!("board")
            )
        );
    }
}

//! Linux and macOS: each action starts this program again as `host-supervise`.

use super::job::{Job, Program, Targets, Task};
use super::supervise::{self, Exit, Failure, Report, Reports, Stop};
use super::{marker, protection, Around, Frame, Order, Processes, Running};
use crate::host_control::Folder;
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::{landlock::searched, Linux as System};
#[cfg(target_os = "macos")]
use crate::host_sandbox::macos::{searched, MacOs as System};
use crate::host_sandbox::Checked;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::Duration;

/// In the hub home. The check from the inside tries to reach this file and not the token.
const TEST_FILE: &str = "host-check";
/// Reports that wait for the hub. A command that prints faster has to wait too.
const WAITING: usize = 16;
/// What a shell gives for a program that signal 9 ended.
const KILLED: i32 = 137;

impl Processes for System {
    fn open(&self, folder: Folder) -> Result<Checked, String> {
        Checked::new(folder)
    }

    fn searched(&self) -> Vec<PathBuf> {
        searched()
    }

    fn marker(&self) -> Result<u64, String> {
        marker::choose()
    }

    fn start(&self, around: &Around, order: &Order) -> Result<Box<dyn Running>, String> {
        let task = Task::Run {
            command: order.command.clone(),
            start: order.start.clone(),
            user: order.user.clone(),
            language: order.language.clone(),
        };
        let started = supervise::start(&supervisor(), &job(around, task)?);
        let (stop, reports) = started.map_err(|e| e.to_string())?;
        let (sender, frames) = mpsc::sync_channel(WAITING);
        let thread = std::thread::Builder::new().name("host-reports".into());
        // Without the thread the reports are dropped here, and `stop` with them.
        let spawned = thread.spawn(move || pass_on(reports, &sender));
        spawned.map_err(|e| e.to_string())?;
        Ok(Box::new(Supervised {
            stop: Some(stop),
            frames,
        }))
    }

    fn sweep(&self, marker: u64) -> bool {
        match marker::sweep(marker) {
            Ok(left) => left == 0,
            Err(e) => {
                eprintln!("host command: {e}");
                false
            }
        }
    }

    fn tidy(&self, around: &Around) -> Result<(), String> {
        super::tidy::run(&supervisor(), &job(around, Task::Tidy)?).map_err(in_words)
    }

    fn check(&self, around: &Around) -> Result<(), String> {
        let targets = targets(around)?;
        protection::check(&supervisor(), &around.folders, &targets).map_err(in_words)
    }
}

fn supervisor() -> Program {
    Program::this("host-supervise")
}

fn in_words(f: Failure) -> String {
    format!("{}: {}", f.check, f.why)
}

fn job(around: &Around, task: Task) -> Result<Job, String> {
    Ok(Job {
        folders: around.folders.clone(),
        marker: around.marker,
        targets: targets(around)?,
        task,
    })
}

fn targets(around: &Around) -> Result<Targets, String> {
    Ok(Targets {
        hub_home: around.home.clone(),
        hub_state: around.hub.join(".dtech-aidlc"),
        test_file: test_file(&around.home).map_err(|e| format!("{TEST_FILE}: {e}"))?,
        port: around.port,
        hub: std::process::id(),
        supervisor: 0,
    })
}

/// Without the file every try would fail for the wrong reason.
fn test_file(home: &Path) -> io::Result<PathBuf> {
    let path = home.join(TEST_FILE);
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    Ok(path)
}

/// A command and its supervisor.
struct Supervised {
    /// Dropped to stop it.
    stop: Option<Stop>,
    frames: Receiver<Frame>,
}

impl Running for Supervised {
    fn next(&mut self, wait: Duration) -> Option<Frame> {
        match self.frames.recv_timeout(wait) {
            Ok(frame) => Some(frame),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Frame::Lost),
        }
    }

    fn stop(&mut self) {
        self.stop = None;
    }
}

/// Reads to the end, also when nobody listens any more: the supervisor must be collected.
fn pass_on(reports: Reports, to: &SyncSender<Frame>) {
    for report in reports {
        let _ = to.send(frame(report));
    }
}

fn frame(report: Report) -> Frame {
    match report {
        Report::Ready => Frame::Ready,
        Report::Failed { check, why } => Frame::Failed { check, why },
        Report::Output(bytes) => Frame::Output(bytes),
        Report::Ended { exit, left } => Frame::Ended {
            // As a shell gives it.
            exit: match exit {
                Some(Exit::Code(code)) => code,
                Some(Exit::Signal(signal)) => 128 + signal,
                None => KILLED,
            },
            left: left > 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_becomes_the_number_a_shell_gives() {
        let of = |exit, left| frame(Report::Ended { exit, left });
        let ended = |exit, left| Frame::Ended { exit, left };
        assert_eq!(of(Some(Exit::Code(7)), 0), ended(7, false));
        assert_eq!(of(Some(Exit::Signal(11)), 0), ended(139, false));
        assert_eq!(of(None, 2), ended(137, true));
    }

    #[test]
    fn test_file_is_private_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let home = PathBuf::from(format!("/var/tmp/aidlc-h-file-{}", crate::util::uniq()));
        std::fs::create_dir(&home).unwrap();
        let path = test_file(&home).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::write(&path, "kept").unwrap();
        test_file(&home).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"kept");
        std::fs::remove_dir_all(home).unwrap();
    }
}

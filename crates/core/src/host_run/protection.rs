//! "Check protection": the check from the inside, and whether processes that detach themselves
//! are ended, by the supervisor and, when it is killed, by the hub.

use super::job::{Job, Program, Targets, Task};
use super::supervise::{self, complete, Failure, Report};
use super::{ending, marker};
use crate::host_sandbox::linux::landlock::Checked;
use std::time::{Duration, Instant};

const LONGEST_CHECK: Duration = Duration::from_secs(30);
/// Its child leaves the session twice and would outlive the shell.
const DETACHING: &str = "(setsid setsid sleep 60 &); echo started; sleep 60";

/// Runs all of it. `supervisor` starts `host-supervise`; the work folder is the first of `folders`.
pub fn check(supervisor: &Program, folders: &[Checked], targets: &Targets) -> Result<(), Failure> {
    let job = |task| {
        let marker = marker::choose().map_err(|why| Failure::new("marker", why))?;
        Ok(Job {
            folders: folders.to_vec(),
            marker,
            targets: targets.clone(),
            task,
        })
    };
    complete(supervisor, &job(Task::Check)?, LONGEST_CHECK)?;
    let start = folders
        .first()
        .map(|c| c.folder.path.clone())
        .ok_or_else(|| Failure::new("work-folder", "there is none"))?;
    for (name, is_killed) in [("detached", false), ("supervisor-killed", true)] {
        let task = Task::Run {
            command: DETACHING.into(),
            start: start.clone(),
            user: String::new(),
            language: "C".into(),
        };
        let job = job(task)?;
        let ended = detach(supervisor, &job, is_killed);
        // Also after a failure nothing of it may stay.
        let left = marker::sweep(job.marker).map_err(|why| Failure::new(name, why))?;
        ended.map_err(|why| Failure::new(name, why))?;
        if left > 0 {
            return Err(Failure::new(name, format!("{left} processes are left")));
        }
    }
    Ok(())
}

fn detach(supervisor: &Program, job: &Job, is_killed: bool) -> Result<(), String> {
    let (stop, mut reports) = supervise::start(supervisor, job).map_err(|e| e.to_string())?;
    let is_started = reports
        .by_ref()
        .take_while(|r| matches!(r, Report::Ready | Report::Output(_)))
        .any(|r| matches!(r, Report::Output(_)));
    if !is_started || !marker::is_running(job.marker) {
        return Err("the test process did not start".into());
    }
    if is_killed {
        reports.kill_supervisor();
        // The caller looks for what is left.
        return Ok(());
    }
    let from = Instant::now();
    drop(stop);
    match reports.last() {
        Some(Report::Ended { left: 0, .. }) if !marker::is_running(job.marker) => Ok(()),
        _ if from.elapsed() >= ending::LONGEST => Err("it was not ended in time".into()),
        last => Err(format!("it was not ended: {last:?}")),
    }
}

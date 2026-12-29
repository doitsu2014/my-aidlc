//! Ends a group of processes that may keep forking: pause all, kill all, and look again until none
//! is left. A signal goes to a handle of a process that was looked at after the handle was
//! opened, so it never reaches another process that got the same number.

#[cfg(target_os = "macos")]
use crate::host_sandbox::macos::raw;
#[cfg(target_os = "macos")]
use rustix::process::kill_process;
#[cfg(target_os = "linux")]
use rustix::process::{pidfd_open, pidfd_send_signal, PidfdFlags};
use rustix::process::{Pid, Signal};
use std::collections::HashSet;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// How long the processes of a command may take to end.
pub const LONGEST: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(5);
/// One look through `/proc` can miss a process that is just being started.
const LOOKS: usize = 3;
/// New processes are looked for this often before the paused ones are killed.
const ROUNDS: usize = 50;

/// Processes that belong together. A process that has ended but was not collected yet is not one.
pub trait Group {
    fn members(&self) -> Vec<i32>;

    /// Whether `pid` belongs to the group at this moment.
    fn holds(&self, pid: i32) -> bool;

    /// Whether no process is left and none can come.
    fn is_over(&self) -> bool {
        (0..LOOKS).all(|_| {
            sleep(PAUSE);
            self.members().is_empty()
        })
    }
}

/// Ends all of `group`. Returns the processes that are left after `longest`.
pub fn end(group: &impl Group, longest: Duration) -> Vec<i32> {
    let until = Instant::now() + longest;
    loop {
        pause(group);
        for pid in group.members() {
            signal(group, pid, Signal::KILL);
        }
        if group.is_over() {
            return Vec::new();
        }
        if Instant::now() >= until {
            return group.members();
        }
    }
}

/// Pauses all, also those that were started meanwhile.
fn pause(group: &impl Group) {
    let mut paused = HashSet::new();
    for _ in 0..ROUNDS {
        let mut new = group.members();
        new.retain(|pid| paused.insert(*pid));
        if new.is_empty() {
            return;
        }
        for pid in new {
            signal(group, pid, Signal::STOP);
        }
    }
}

#[cfg(target_os = "linux")]
fn signal(group: &impl Group, number: i32, signal: Signal) {
    let handle = Pid::from_raw(number).map(|pid| pidfd_open(pid, PidfdFlags::empty()));
    // No handle or no delivery: it has ended, or the next look finds it again.
    let Some(Ok(handle)) = handle else { return };
    if group.holds(number) {
        let _ = pidfd_send_signal(handle, signal);
    }
}

/// macOS has no handle of a process, so it is looked at directly before the signal. Numbers are
/// given in order there: the same one comes back only after all others.
#[cfg(target_os = "macos")]
fn signal(group: &impl Group, number: i32, signal: Signal) {
    let Some(pid) = Pid::from_raw(number) else {
        return;
    };
    if group.holds(number) {
        let _ = kill_process(pid, signal);
    }
}

/// The numbers of all processes that this user can see.
#[cfg(target_os = "macos")]
pub fn all() -> Vec<i32> {
    raw::processes()
}

/// The parent of a process that still runs.
#[cfg(target_os = "macos")]
pub fn parent(pid: i32) -> Option<i32> {
    raw::parent(pid).ok()
}

/// The numbers of all processes that this user can see.
#[cfg(target_os = "linux")]
pub fn all() -> Vec<i32> {
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    entries
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect()
}

/// The parent of a process that still runs.
#[cfg(target_os = "linux")]
pub fn parent(pid: i32) -> Option<i32> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // The name before it can hold spaces and brackets.
    let mut after_name = stat.rsplit_once(')')?.1.split_whitespace();
    let state = after_name.next()?;
    let parent = after_name.next()?.parse().ok()?;
    (!["Z", "X"].contains(&state)).then_some(parent)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::{Child, Command};

    /// A group whose numbers were read before another process got one of them.
    struct Reused(i32);

    impl Group for Reused {
        fn members(&self) -> Vec<i32> {
            vec![self.0]
        }
        fn holds(&self, _: i32) -> bool {
            false
        }
    }

    struct One(i32);

    impl Group for One {
        fn members(&self) -> Vec<i32> {
            parent(self.0).map(|_| self.0).into_iter().collect()
        }
        fn holds(&self, pid: i32) -> bool {
            pid == self.0
        }
    }

    fn sleeping() -> Child {
        Command::new("sleep").arg("60").spawn().unwrap()
    }

    #[test]
    fn end_leaves_a_process_with_a_reused_number_alone() {
        let mut other = sleeping();
        let pid = other.id() as i32;
        assert_eq!(end(&Reused(pid), Duration::from_millis(100)), [pid]);
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        assert!(!state.contains(") T "), "{state}");
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn end_kills_a_member_and_does_not_count_one_that_was_not_collected() {
        let mut child = sleeping();
        assert_eq!(end(&One(child.id() as i32), LONGEST), Vec::<i32>::new());
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn parent_of_a_process_is_read_after_its_name() {
        let me = std::process::id() as i32;
        assert_eq!(parent(me), Some(std::os::unix::process::parent_id() as i32));
        assert!(all().contains(&me));
        assert_eq!(parent(-1), None);
    }
}

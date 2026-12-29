//! The marker of a command: a number that is the limit for message queues of all its processes.
//! None of them can change or hide it, so the hub finds them also when the supervisor is gone.

use super::ending::{self, Group, LONGEST};
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::limits;
#[cfg(target_os = "macos")]
use crate::host_sandbox::macos;
#[cfg(target_os = "linux")]
use nix::sys::resource::{getrlimit, Resource};
#[cfg(target_os = "linux")]
use std::collections::HashSet;

/// A random number that no running process has as this limit.
#[cfg(target_os = "linux")]
pub fn choose() -> Result<u64, String> {
    let (hard, _) = limits::hard()?;
    let in_use: HashSet<u64> = ending::all().into_iter().filter_map(of).collect();
    limits::marker(hard, |marker| in_use.contains(&marker))
}

/// A random number whose sandbox no running process has.
#[cfg(target_os = "macos")]
pub fn choose() -> Result<u64, String> {
    macos::can_search()?;
    let mut random = [0; 8];
    crate::util::os_random(&mut random).map_err(|e| e.to_string())?;
    // It is a positive number in the database too.
    let marker = 1 + (u64::from_le_bytes(random) >> 2);
    if is_running(marker) {
        return Err("no free marker was found".into());
    }
    Ok(marker)
}

/// Ends all processes with this marker. Returns how many are left. Refuses a number that other
/// processes can have, for example from a changed database.
pub fn sweep(marker: u64) -> Result<usize, String> {
    #[cfg(target_os = "linux")]
    let is_marker = {
        let (soft, hard) = getrlimit(Resource::RLIMIT_MSGQUEUE).map_err(|e| e.to_string())?;
        marker != 0 && marker != soft && marker < hard
    };
    #[cfg(target_os = "macos")]
    let is_marker = {
        // Without the search "none is left" would mean nothing.
        macos::can_search()?;
        marker != 0
    };
    if !is_marker {
        return Err(format!("{marker} is not the marker of a command"));
    }
    Ok(ending::end(&Marked(marker), LONGEST).len())
}

/// Whether a process with this marker runs.
pub(super) fn is_running(marker: u64) -> bool {
    !Marked(marker).members().is_empty()
}

pub(super) struct Marked(pub u64);

impl Group for Marked {
    fn members(&self) -> Vec<i32> {
        let mut all = ending::all();
        all.retain(|pid| self.holds(*pid) && ending::parent(*pid).is_some());
        all
    }

    fn holds(&self, pid: i32) -> bool {
        #[cfg(target_os = "macos")]
        return macos::is_marked(pid, self.0);
        #[cfg(target_os = "linux")]
        return of(pid) == Some(self.0);
    }
}

/// The limit of a process, if it is a marker: then the soft and the hard limit are the same.
/// Every process can be read, also one that is not dumpable.
#[cfg(target_os = "linux")]
fn of(pid: i32) -> Option<u64> {
    read(&std::fs::read_to_string(format!("/proc/{pid}/limits")).ok()?)
}

#[cfg(target_os = "linux")]
fn read(limits: &str) -> Option<u64> {
    let line = limits
        .lines()
        .find_map(|l| l.strip_prefix("Max msgqueue size"))?;
    let mut words = line.split_whitespace();
    let (soft, hard) = (words.next()?, words.next()?);
    (soft == hard).then(|| soft.parse().ok()).flatten()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn marker_is_read_only_when_both_limits_are_the_same() {
        let line = |limits: &str| {
            format!("Max pending signals 1 1 signals\nMax msgqueue size {limits} bytes\n")
        };
        assert_eq!(read(&line("4711   4711")), Some(4_711));
        assert_eq!(read(&line("4711   819200")), None);
        assert_eq!(read(&line("unlimited unlimited")), None);
        assert_eq!(read(""), None);
    }

    #[test]
    fn choose_gives_a_marker_that_no_process_has() {
        let marker = choose().unwrap();
        assert!(!is_running(marker));
    }

    /// The limit that every process of the user has would end them all.
    #[test]
    fn sweep_refuses_the_limit_of_other_processes() {
        let (soft, hard) = getrlimit(Resource::RLIMIT_MSGQUEUE).unwrap();
        for marker in [0, soft, hard, u64::MAX] {
            assert!(sweep(marker).is_err(), "{marker}");
        }
    }
}

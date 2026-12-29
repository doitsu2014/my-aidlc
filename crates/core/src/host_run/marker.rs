//! The marker of a command: a number that is the limit for message queues of all its processes.
//! None of them can change or hide it, so the hub finds them also when the supervisor is gone.

use super::ending::{self, Group, LONGEST};
use crate::host_sandbox::linux::limits;
use nix::sys::resource::{getrlimit, Resource};
use std::collections::HashSet;

/// A random number that no running process has as this limit.
pub fn choose() -> Result<u64, String> {
    let (hard, _) = limits::hard()?;
    let in_use: HashSet<u64> = ending::all().into_iter().filter_map(of).collect();
    limits::marker(hard, |marker| in_use.contains(&marker))
}

/// Ends all processes with this marker. Returns how many are left. Refuses a number that other
/// processes can have, for example from a changed database.
pub fn sweep(marker: u64) -> Result<usize, String> {
    let (soft, hard) = getrlimit(Resource::RLIMIT_MSGQUEUE).map_err(|e| e.to_string())?;
    if marker == 0 || marker == soft || marker >= hard {
        return Err(format!("{marker} is not the marker of a command"));
    }
    Ok(ending::end(&Marked(marker), LONGEST).len())
}

/// Whether a process with this marker runs.
pub(super) fn is_running(marker: u64) -> bool {
    !Marked(marker).members().is_empty()
}

struct Marked(u64);

impl Group for Marked {
    fn members(&self) -> Vec<i32> {
        let mut all = ending::all();
        all.retain(|pid| self.holds(*pid) && ending::parent(*pid).is_some());
        all
    }

    fn holds(&self, pid: i32) -> bool {
        of(pid) == Some(self.0)
    }
}

/// The limit of a process, if it is a marker: then the soft and the hard limit are the same.
/// Every process can be read, also one that is not dumpable.
fn of(pid: i32) -> Option<u64> {
    read(&std::fs::read_to_string(format!("/proc/{pid}/limits")).ok()?)
}

fn read(limits: &str) -> Option<u64> {
    let line = limits
        .lines()
        .find_map(|l| l.strip_prefix("Max msgqueue size"))?;
    let mut words = line.split_whitespace();
    let (soft, hard) = (words.next()?, words.next()?);
    (soft == hard).then(|| soft.parse().ok()).flatten()
}

#[cfg(test)]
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

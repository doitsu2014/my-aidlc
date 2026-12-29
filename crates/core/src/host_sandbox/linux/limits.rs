//! The limits a command gets before the filter closes them: its marker, by which the hub finds
//! all its processes again, and no crash file.

use crate::util;
use nix::sys::resource::{getrlimit, setrlimit, Resource};

/// Below this there are too few numbers to choose from.
pub const SMALLEST_HARD_MARKER: u64 = 1_024;
/// Not above it: the marker is a number in the database and in `/proc/<pid>/limits`.
const LARGEST: u64 = 1 << 40;
/// Stops a crash helper, which would run outside the sandbox. 0 does not stop one.
pub const CRASH: u64 = 1;

/// The hard limits of this process for the marker and for crash files.
pub fn hard() -> Result<(u64, u64), String> {
    let of = |r| {
        getrlimit(r)
            .map(|(_, hard)| hard)
            .map_err(|e| e.to_string())
    };
    Ok((of(Resource::RLIMIT_MSGQUEUE)?, of(Resource::RLIMIT_CORE)?))
}

/// A random marker: at least 1 and below the hard limit, which other processes normally have.
pub fn marker(hard: u64, in_use: impl Fn(u64) -> bool) -> Result<u64, String> {
    if hard < SMALLEST_HARD_MARKER {
        return Err("the limit for message queues is too small for a marker".into());
    }
    let choices = hard.min(LARGEST) - 1;
    for _ in 0..1_000 {
        let mut random = [0; 8];
        util::os_random(&mut random).map_err(|e| e.to_string())?;
        let marker = 1 + u64::from_le_bytes(random) % choices;
        if !in_use(marker) {
            return Ok(marker);
        }
    }
    Err("no free marker was found".into())
}

/// Sets the limits of this process and all it starts.
pub fn set(marker: u64) -> Result<(), String> {
    for (name, resource, value) in [
        ("marker", Resource::RLIMIT_MSGQUEUE, marker),
        ("crash", Resource::RLIMIT_CORE, CRASH),
        ("real-time priority", Resource::RLIMIT_RTPRIO, 0),
        ("priority", Resource::RLIMIT_NICE, 0),
    ] {
        setrlimit(resource, value, value).map_err(|e| format!("limit {name}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC36.
    #[test]
    fn markers_stay_below_the_hard_limit() {
        for hard in [SMALLEST_HARD_MARKER, 819_200, u64::MAX] {
            for _ in 0..1_000 {
                let m = marker(hard, |_| false).unwrap();
                assert!(m >= 1 && m < hard && i64::try_from(m).is_ok(), "{m} {hard}");
            }
        }
        assert!(marker(SMALLEST_HARD_MARKER - 1, |_| false).is_err());
    }

    #[test]
    fn marker_in_use_is_not_chosen() {
        for _ in 0..100 {
            assert!(marker(1_024, |m| m > 700).is_ok_and(|m| m <= 700));
        }
        assert!(marker(1_024, |_| true).is_err());
    }
}

//! What the system says about a process, so that a session is recognised by its number and its
//! birth. `ps -o lstart` is not enough: on Linux it adds the time since the system started to the
//! wall clock, so the same process shows another start after the clock was set.

#[cfg(any(test, not(target_os = "linux")))]
use std::process::Command;

/// The answer about one process number.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Found {
    /// No process has the number, or it has ended and only its parent has not asked for the end.
    Nothing,
    /// The system did not say.
    Unknown,
    Process {
        /// Tells two processes with the same number apart. On Linux and macOS it stays the same
        /// as long as the process lives, also when the clock is set.
        born: String,
        leads_group: bool,
    },
}

/// Looks for the process with the number `pid`.
pub(crate) fn look(pid: u32) -> Found {
    #[cfg(target_os = "linux")]
    return look_in_proc(pid);
    #[cfg(not(target_os = "linux"))]
    look_with_ps(pid)
}

#[cfg(target_os = "linux")]
fn look_in_proc(pid: u32) -> Found {
    const NO_SUCH_PROCESS: i32 = 3;
    match std::fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()
            .and_then(|boot| read_stat(pid, &String::from_utf8_lossy(&stat), boot.trim()))
            .unwrap_or(Found::Unknown),
        // Without a mounted `/proc` no process has a file there.
        Err(e)
            if (e.kind() == std::io::ErrorKind::NotFound
                || e.raw_os_error() == Some(NO_SUCH_PROCESS))
                && std::path::Path::new("/proc/self/stat").exists() =>
        {
            Found::Nothing
        }
        Err(_) => Found::Unknown,
    }
}

/// Reads `/proc/<pid>/stat`: born is the start in clock ticks since the system started, with the
/// id of that start of the system. `None` when the text is not as expected.
#[cfg(target_os = "linux")]
fn read_stat(pid: u32, stat: &str, boot: &str) -> Option<Found> {
    // The name before the last bracket can hold spaces and brackets itself.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let (state, group, ticks) = (fields.first()?, fields.get(2)?, fields.get(19)?);
    if has_ended(state) {
        return Some(Found::Nothing);
    }
    if boot.is_empty() || ticks.parse::<u64>().is_err() {
        return None;
    }
    Some(Found::Process {
        born: format!("{boot}/{ticks}"),
        leads_group: *group == pid.to_string(),
    })
}

/// Born is the start time that `ps` shows. macOS stores it once, when the process starts. `ps`
/// prints it in the time zone of whoever asks, so the zone is fixed here.
#[cfg(any(test, not(target_os = "linux")))]
fn look_with_ps(pid: u32) -> Found {
    let asked = Command::new("ps")
        .args(["-o", "pgid=", "-o", "stat=", "-o", "lstart="])
        .args(["-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .env("TZ", "UTC0")
        .output();
    match asked {
        Ok(o) => read_ps(
            pid,
            o.status.code(),
            &String::from_utf8_lossy(&o.stdout),
            &String::from_utf8_lossy(&o.stderr),
        ),
        Err(_) => Found::Unknown,
    }
}

#[cfg(any(test, not(target_os = "linux")))]
fn read_ps(pid: u32, code: Option<i32>, stdout: &str, stderr: &str) -> Found {
    let mut fields = stdout.split_whitespace();
    match (code, fields.next(), fields.next()) {
        (Some(1), None, None) if stderr.trim().is_empty() => Found::Nothing,
        (Some(0), Some(_), Some(state)) if has_ended(state) => Found::Nothing,
        (Some(0), Some(group), Some(_)) => {
            let born = fields.collect::<Vec<_>>().join(" ");
            if born.is_empty() {
                return Found::Unknown;
            }
            Found::Process {
                born,
                leads_group: group == pid.to_string(),
            }
        }
        _ => Found::Unknown,
    }
}

/// Whether `state` is that of a process that has ended but still has its number: `Z`, and on Linux
/// also `X`.
fn has_ended(state: &str) -> bool {
    state.starts_with(['Z', 'X'])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::removal::tests::group_leader;

    fn leads_group(found: Found) -> bool {
        matches!(found, Found::Process { born, leads_group: true } if !born.is_empty())
    }

    /// Both ways to look. What `ps` calls the birth is not compared here: on Linux it moves with
    /// the clock.
    #[test]
    fn process_is_found_until_it_ends() {
        for look in [look, look_with_ps] {
            let mut child = group_leader();
            let pid = child.id();
            assert!(leads_group(look(pid)), "{:?}", look(pid));
            child.kill().unwrap();
            // Nobody has waited for it, so it keeps its number.
            let t = std::time::Instant::now();
            while look(pid) != Found::Nothing {
                assert!(t.elapsed().as_secs() < 10, "{:?}", look(pid));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            child.wait().unwrap();
            assert_eq!(look(pid), Found::Nothing);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stat_with_brackets_in_the_name() {
        let stat = |state: &str| {
            format!(
                "77 (a) S 1 (b)) {state} 1 77 77 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 3426543 9 8"
            )
        };
        let process = |leads_group| Found::Process {
            born: "boot/3426543".into(),
            leads_group,
        };
        assert_eq!(read_stat(77, &stat("S"), "boot"), Some(process(true)));
        assert_eq!(read_stat(78, &stat("S"), "boot"), Some(process(false)));
        for ended in ["Z", "X"] {
            assert_eq!(read_stat(77, &stat(ended), "boot"), Some(Found::Nothing));
        }
        assert_eq!(read_stat(77, &stat("S"), ""), None);
        assert_eq!(read_stat(77, "77 (sleep) S 1 77", "boot"), None);
    }

    #[test]
    fn answers_of_ps() {
        let shown = "   77 Ss   Mon Jan  1 00:00:00 2001\n";
        let process = |leads_group| Found::Process {
            born: "Mon Jan 1 00:00:00 2001".into(),
            leads_group,
        };
        for (pid, code, stdout, stderr, expected) in [
            (77, Some(0), shown, "", process(true)),
            (78, Some(0), shown, "", process(false)),
            (
                77,
                Some(0),
                "77 Z+ Mon Jan  1 00:00:00 2001",
                "",
                Found::Nothing,
            ),
            (77, Some(1), "", "", Found::Nothing),
            (77, Some(1), "", "ps: not permitted", Found::Unknown),
            (77, Some(0), "", "", Found::Unknown),
            (77, Some(0), "77 Ss", "", Found::Unknown),
            (77, None, "", "", Found::Unknown),
        ] {
            let found = read_ps(pid, code, stdout, stderr);
            assert_eq!(found, expected, "{code:?} {stdout:?} {stderr:?}");
        }
    }
}

//! Contract tests of the search by marker, after the supervisor was killed.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::supervise::Report;
use dtech_aidlc_core::host_run::{marker, protection};
use host::{program, wait_until, Fixture};
use std::process::Command;

/// Detached children that clear their environment, become the parent of their orphans, hide from
/// `ptrace` and keep forking.
const HIDING: &str = r#"
cat > hide.py <<'END'
import ctypes, os, time
libc = ctypes.CDLL(None)
os.setsid()
os.environ.clear()
SET_DUMPABLE, SET_CHILD_SUBREAPER = 4, 36
assert libc.prctl(SET_DUMPABLE, 0, 0, 0, 0) == 0
assert libc.prctl(SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0
while True:
    if os.fork() == 0:
        if os.fork() == 0:
            os.setsid()
            os.execv("/usr/bin/sleep", ["sleep", "30"])
        os._exit(0)
    os.wait()
    time.sleep(0.02)
END
python3 hide.py & python3 hide.py & sleep 60
"#;

/// AC29.
#[test]
fn processes_of_a_killed_supervisor_are_found_and_ended() {
    let f = Fixture::new();
    let mut outside = Command::new("sleep").arg("30").spawn().unwrap();
    let (_stop, mut reports) = f.start(HIDING);
    assert_eq!(reports.next(), Some(Report::Ready));
    wait_until("they fork", || f.processes().len() > 20);

    let supervisor = reports.supervisor().to_string();
    let killed = Command::new("kill").args(["-9", &supervisor]).status();
    assert!(killed.unwrap().success());
    // The missing last report tells the hub that the supervisor was lost.
    assert!(reports.all(|r| matches!(r, Report::Output(_))));
    assert!(!f.processes().is_empty(), "they outlive the supervisor");

    assert_eq!(marker::sweep(f.marker), Ok(0));
    f.assert_no_process();
    assert!(outside.try_wait().unwrap().is_none(), "the same name");
    outside.kill().unwrap();
    outside.wait().unwrap();
}

/// AC10, AC14: what turning host control on and "Check protection" run.
#[test]
fn protection_holds_on_this_machine() {
    let f = Fixture::new();
    let job = f.command("");
    let supervisor = program("host-supervise");
    assert_eq!(
        protection::check(&supervisor, &job.folders, &job.targets),
        Ok(())
    );
}

/// A folder that was replaced after the hub looked at it.
#[test]
fn protection_names_the_check_that_failed() {
    let f = Fixture::new();
    let job = f.command("");
    std::fs::rename(f.work(), f.root.join("old")).unwrap();
    std::fs::create_dir(f.work()).unwrap();
    let supervisor = program("host-supervise");
    let failure = protection::check(&supervisor, &job.folders, &job.targets).unwrap_err();
    assert_eq!(failure.check, "landlock", "{failure:?}");
}

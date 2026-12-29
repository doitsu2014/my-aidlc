//! Contract tests of the two processes around a host command, with the real program.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::job::{receive, Task};
use host::{program, Fixture};
use std::process::Stdio;

/// AC10: this kernel gives every protection the check asks for.
#[test]
fn all_checks_pass_on_this_machine() {
    let f = Fixture::new();
    let started =
        program("host-inner").start_inner(&f.job(Task::Check), Stdio::inherit(), Stdio::inherit());
    let (mut child, mut channel) = started.unwrap();
    assert_eq!(receive(&mut channel).unwrap().unwrap(), "ready");
    assert_eq!(receive(&mut channel).unwrap(), None);
    assert!(child.wait().unwrap().success());
}

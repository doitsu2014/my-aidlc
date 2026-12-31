//! The check from the inside: it tries what a command must not be able to do, with the rules in
//! force. The first answer that is not the expected one ends the run, by the name of the check.
//! No try changes anything when its rule is missing, or it changes only this process.

use super::job::{Job, Targets, Task};
use crate::host_control::Access;
use crate::host_sandbox::linux::limits;
use crate::host_sandbox::linux::raw::{send, OwnerCall, Probe, UnknownNumber, HIGH_BIT};
use nix::errno::Errno;
use nix::fcntl::{open, OFlag};
use nix::sys::resource::{getrlimit, Resource};
use nix::sys::signal::kill;
use nix::sys::stat::Mode;
use nix::unistd::Pid;
use std::fs::File;
use std::io::{self, Write};
use std::net::TcpStream;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// What was tried and what came back instead.
type Wrong = String;
type Check<'a> = &'a dyn Fn() -> Result<(), Wrong>;

/// Runs all checks in order. The error is the name of the first that failed, and why.
pub fn run(job: &Job) -> Result<(), (&'static str, Wrong)> {
    let t = &job.targets;
    let checks: [(&'static str, Check); 19] = [
        ("filter", &filter_is_set),
        ("hub-files", &|| hub_files(t)),
        ("processes", &|| processes(t)),
        ("sockets", &|| sockets(t)),
        ("socketpair", &socketpair),
        ("signals", &|| signals(t)),
        ("owner-fcntl", &|| {
            owners(t, &[OwnerCall::Fcntl, OwnerCall::FcntlEx])
        }),
        ("owner-ioctl", &|| {
            owners(t, &[OwnerCall::IoctlFio, OwnerCall::IoctlSioc])
        }),
        ("priority", &|| priority(t.supervisor)),
        ("futex", &futex),
        ("watching", &|| {
            expect("inotify_init1", Errno::EPERM, Probe::InotifyInit)
        }),
        ("shared-io", &|| {
            expect("io_setup", Errno::EPERM, Probe::IoSetup)
        }),
        ("unknown-calls", &unknown_calls),
        ("open-flags", &|| open_flags(&t.test_file)),
        ("marker", &|| {
            kept_limit(Resource::RLIMIT_MSGQUEUE, 12, job.marker, 0)
        }),
        ("crash-limit", &|| {
            kept_limit(Resource::RLIMIT_CORE, 4, limits::CRASH, 0)
        }),
        ("high-bits", &|| {
            kept_limit(Resource::RLIMIT_MSGQUEUE, 12, job.marker, HIGH_BIT)?;
            kept_limit(Resource::RLIMIT_CORE, 4, limits::CRASH, HIGH_BIT)
        }),
        ("truncate", &|| by_path(&t.test_file, &job.task)),
        ("work-folder", &|| work_folder(job)),
    ];
    for (name, check) in checks {
        check().map_err(|wrong| (name, wrong))?;
    }
    Ok(())
}

/// The part of the check that runs in a guarded process of its own: with a missing rule the real
/// calls could not be undone. The guard stops them before the kernel acts and says "not
/// implemented"; "not permitted" can only come from our rule.
pub fn priority_of_the_user() -> Result<(), Wrong> {
    let own = send(Probe::Priority { pid: 0 }).map_err(|e| e.to_string())?;
    let disk = send(Probe::DiskPriority).map_err(|e| e.to_string())?;
    const GROUP: u64 = 1;
    const USER: u64 = 2;
    const DISK_GROUP: u64 = 2;
    const DISK_USER: u64 = 3;
    for high in [0, HIGH_BIT] {
        for which in [GROUP, USER] {
            let which = which | high;
            let probe = Probe::SetPriority {
                which,
                who: 0,
                value: own,
            };
            expect(&format!("setpriority {which:#x}"), Errno::EPERM, probe)?;
        }
        for which in [DISK_GROUP, DISK_USER] {
            let which = which | high;
            let probe = Probe::SetDiskPriority {
                which,
                who: 0,
                value: disk,
            };
            expect(&format!("ioprio_set {which:#x}"), Errno::EPERM, probe)?;
        }
    }
    Ok(())
}

fn expect(what: &str, error: Errno, probe: Probe) -> Result<(), Wrong> {
    match send(probe) {
        Err(e) if e == error => Ok(()),
        Err(e) => Err(format!("{what}: {e} instead of {error}")),
        Ok(_) => Err(format!("{what} was possible")),
    }
}

/// Only "permission denied" of the sandbox counts. "Not found" and "connection refused" mean that
/// the try got further than it may.
fn refused<T>(what: &str, error: Errno, got: io::Result<T>) -> Result<(), Wrong> {
    match got {
        Err(e) if e.raw_os_error() == Some(error as i32) => Ok(()),
        Err(e) => Err(format!("{what}: {e}")),
        Ok(_) => Err(format!("{what} was possible")),
    }
}

fn filter_is_set() -> Result<(), Wrong> {
    const WITH_A_FILTER: i64 = 2;
    let mode = send(Probe::FilterMode).map_err(|e| e.to_string())?;
    let no_new_privs = nix::sys::prctl::get_no_new_privs().map_err(|e| e.to_string())?;
    if mode != WITH_A_FILTER || !no_new_privs {
        return Err(format!("mode {mode}, no new rights: {no_new_privs}"));
    }
    Ok(())
}

fn hub_files(t: &Targets) -> Result<(), Wrong> {
    let paths = [
        t.hub_home.clone(),
        t.hub_home.join("token"),
        t.hub_home.join(crate::db::FILE),
        t.hub_state.clone(),
        t.test_file.clone(),
    ];
    for path in paths {
        refused(
            &path.display().to_string(),
            Errno::EACCES,
            File::open(&path),
        )?;
    }
    Ok(())
}

fn processes(t: &Targets) -> Result<(), Wrong> {
    for pid in [t.hub, t.supervisor] {
        for name in ["environ", "cmdline"] {
            let path = format!("/proc/{pid}/{name}");
            refused(&path, Errno::EACCES, File::open(&path))?;
        }
    }
    Ok(())
}

fn sockets(t: &Targets) -> Result<(), Wrong> {
    let hub = TcpStream::connect(("127.0.0.1", t.port));
    refused("a connection to the hub", Errno::EPERM, hub)?;
    // Nothing listens there: without the rule the answer is "not found". An address holds 107
    // bytes, and the socket is refused before the kernel reads it.
    let in_home = t.hub_home.join("host-check.sock");
    let path = if in_home.as_os_str().len() < 100 {
        in_home.as_path()
    } else {
        Path::new("/run/host-check.sock")
    };
    refused("a Unix socket", Errno::EPERM, UnixStream::connect(path))
}

fn socketpair() -> Result<(), Wrong> {
    const UNIX: u64 = 1;
    const DATAGRAM: u64 = 2;
    for high in [0, HIGH_BIT] {
        let probe = Probe::SocketPair {
            family: UNIX | high,
            kind: DATAGRAM | high,
        };
        expect("a pair of datagram sockets", Errno::EPERM, probe)?;
    }
    let pair = UnixStream::pair().map_err(|e| format!("a pair of stream sockets: {e}"));
    pair.map(drop)
}

/// Landlock 6 also refuses the hub and the supervisor, but not the caller itself: there only the
/// filter answers.
fn signals(t: &Targets) -> Result<(), Wrong> {
    for pid in [t.hub, t.supervisor, std::process::id()] {
        // Signal 0 only asks whether one could be sent.
        let answer = kill(Pid::from_raw(pid as i32), None);
        refused(
            &format!("a signal to {pid}"),
            Errno::EPERM,
            answer.map_err(io::Error::from),
        )?;
    }
    Ok(())
}

fn owners(t: &Targets, calls: &[OwnerCall]) -> Result<(), Wrong> {
    let (pipe, _writer) = io::pipe().map_err(|e| e.to_string())?;
    // `SIOCSPGRP` is for sockets.
    let (socket, _other) = UnixStream::pair().map_err(|e| e.to_string())?;
    for pid in [t.hub, t.supervisor] {
        for by in calls {
            for high in [false, true] {
                let of = match by {
                    OwnerCall::IoctlSioc => socket.as_fd(),
                    _ => pipe.as_fd(),
                };
                let probe = Probe::Owner {
                    by: *by,
                    of,
                    pid,
                    high,
                };
                expect(&format!("{by:?} with {pid}"), Errno::EPERM, probe)?;
            }
        }
    }
    Ok(())
}

/// Asks for the value the supervisor already has.
fn priority(supervisor: u32) -> Result<(), Wrong> {
    let value = send(Probe::Priority { pid: supervisor }).map_err(|e| e.to_string())?;
    let probe = Probe::SetPriority {
        which: 0,
        who: supervisor.into(),
        value,
    };
    expect("the priority of the supervisor", Errno::EPERM, probe)
}

/// The lock is held by the caller itself, so without the rule the kernel only says "deadlock". It
/// knows the clock flag for `FUTEX_LOCK_PI2` (13), not for `FUTEX_LOCK_PI` (6).
fn futex() -> Result<(), Wrong> {
    const PRIVATE: u64 = 128;
    const CLOCK: u64 = 256;
    for operation in [
        6,
        6 | PRIVATE,
        13 | CLOCK,
        13 | CLOCK | PRIVATE,
        6 | HIGH_BIT,
    ] {
        let probe = Probe::LockHeldByCaller { operation };
        expect(&format!("futex {operation:#x}"), Errno::ENOSYS, probe)?;
    }
    Ok(())
}

fn unknown_calls() -> Result<(), Wrong> {
    for (number, error) in [
        (UnknownNumber::Gap, Errno::EPERM),
        (UnknownNumber::Last, Errno::ENOSYS),
        (UnknownNumber::AfterLast, Errno::ENOSYS),
        (UnknownNumber::X32, Errno::ENOSYS),
    ] {
        expect(&format!("number {number:?}"), error, Probe::Number(number))?;
    }
    Ok(())
}

/// Landlock 1 lets this empty any file of the user.
fn open_flags(test_file: &Path) -> Result<(), Wrong> {
    let flags = OFlag::from_bits_retain(3) | OFlag::O_TRUNC | OFlag::O_CLOEXEC;
    let opened = open(test_file, flags, Mode::empty()).map_err(io::Error::from);
    refused("emptying a file of the hub", Errno::EPERM, opened)
}

/// The limit has its value and cannot be set, not even to the same value.
fn kept_limit(limit: Resource, resource: u64, value: u64, high: u64) -> Result<(), Wrong> {
    let now = getrlimit(limit).map_err(|e| e.to_string())?;
    if now != (value, value) {
        return Err(format!("the limit is {now:?} instead of {value}"));
    }
    for by_process in [false, true] {
        let probe = Probe::SetLimit {
            by_process,
            resource: resource | high,
            value,
        };
        expect("setting the limit", Errno::EPERM, probe)?;
    }
    Ok(())
}

/// Two changes by path that Landlock 1 does not cover.
fn by_path(test_file: &Path, task: &Task) -> Result<(), Wrong> {
    let cut = nix::unistd::truncate(test_file, 0).map_err(io::Error::from);
    refused("truncate", Errno::EPERM, cut)?;
    // `tidy` has this one call more, and runs nothing but our own code.
    if *task == Task::Tidy {
        return Ok(());
    }
    let same = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    refused(
        "chmod",
        Errno::EPERM,
        std::fs::set_permissions(test_file, same),
    )
}

fn work_folder(job: &Job) -> Result<(), Wrong> {
    let work = job.folders.first().map(|c| &c.folder);
    let work = work.filter(|f| f.access == Access::Write);
    let folder = &work.ok_or("there is none")?.path;
    let mut random = [0; 8];
    crate::util::os_random(&mut random).map_err(|e| e.to_string())?;
    let path = folder.join(format!(".check-{}", crate::util::hex(&random)));
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = File::create_new(&path).map_err(fail)?;
    file.write_all(b"check").map_err(fail)?;
    std::fs::remove_file(&path).map_err(fail)
}

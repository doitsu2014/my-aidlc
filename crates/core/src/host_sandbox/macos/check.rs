//! The check from the inside: it tries what a command must not be able to do, with the profile in
//! force. The first answer that is not the expected one ends the run, by the name of the check.
//! No try changes anything of another process when its rule is missing, and what it makes itself
//! it removes.

use super::adapter::is_marked;
use super::raw::{self, send, OwnerCall, Probe, Shared};
use crate::host_control::Access;
use crate::host_run::job::{Job, Targets};
use crate::util;
use nix::errno::Errno;
use nix::sys::resource::{getrlimit, setrlimit, Resource};
use nix::sys::signal::kill;
use nix::sys::socket::{
    connect, sendto, socketpair, AddressFamily, MsgFlags, SockFlag, SockType, UnixAddr,
};
use nix::unistd::Pid;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::net::{TcpStream, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What was tried and what came back instead.
type Wrong = String;
type Check<'a> = &'a dyn Fn() -> Result<(), Wrong>;

const SET_USER_ID: u32 = 0o4000;

/// Runs all checks in order. The error is the name of the first that failed, and why.
pub fn run(job: &Job, channel: BorrowedFd) -> Result<(), (&'static str, Wrong)> {
    let t = &job.targets;
    let checks: [(&'static str, Check); 19] = [
        ("descriptors", &|| only_own_descriptors(channel)),
        ("sandbox", &|| own_sandbox(job.marker)),
        ("folders", &|| same_folders(job)),
        ("hub-files", &|| hub_files(t)),
        ("other-names", &|| other_names(&t.test_file)),
        ("second-file", &|| second_file(job)),
        ("processes", &|| processes(t)),
        ("sockets", &|| sockets(t)),
        ("socketpair", &|| datagrams(t)),
        ("signals", &|| signals(t)),
        ("owner-fcntl", &|| owners(t, &[OwnerCall::Fcntl])),
        ("owner-ioctl", &|| {
            owners(t, &[OwnerCall::IoctlFio, OwnerCall::IoctlSioc])
        }),
        ("priority", &|| priority(t)),
        ("priority-of-user", &priority_of_the_user),
        ("shared-memory", &shared_memory),
        ("set-user-id", &programs_of_another_user),
        ("crash-limit", &no_crash_file),
        ("services", &no_services),
        ("work-folder", &|| work_folder(job)),
    ];
    for (name, check) in checks {
        check().map_err(|wrong| (name, wrong))?;
    }
    Ok(())
}

/// Only "not permitted" of the sandbox counts. "Not found" and "connection refused" mean that the
/// try got further than it may.
fn refused<T, E: Into<io::Error>>(what: &str, got: Result<T, E>) -> Result<(), Wrong> {
    match got.map_err(Into::into) {
        Err(e) if e.raw_os_error() == Some(Errno::EPERM as i32) => Ok(()),
        Err(e) => Err(format!("{what}: {e}")),
        Ok(_) => Err(format!("{what} was possible")),
    }
}

/// One that the hub left open would still be open in the command, past all rules for files.
fn only_own_descriptors(channel: BorrowedFd) -> Result<(), Wrong> {
    let open = raw::descriptors().map_err(|e| e.to_string())?;
    let other = |n: &&i32| !(0..=2).contains(*n) && **n != channel.as_raw_fd();
    match open.iter().find(other) {
        Some(number) => Err(format!("{number} is open")),
        None => Ok(()),
    }
}

/// The search for the processes of this action must find this one.
fn own_sandbox(marker: u64) -> Result<(), Wrong> {
    if !is_marked(std::process::id() as i32, marker) {
        return Err("this process is not in the sandbox of its action".into());
    }
    Ok(())
}

/// The profile names paths. Each must still be the folder that the hub checked.
fn same_folders(job: &Job) -> Result<(), Wrong> {
    for c in &job.folders {
        let path = &c.folder.path;
        let now = std::fs::symlink_metadata(path);
        let now = now.map_err(|e| format!("{}: {e}", path.display()))?;
        if !now.is_dir() || (now.dev(), now.ino()) != (c.device, c.inode) {
            return Err(format!("{} was replaced", path.display()));
        }
    }
    Ok(())
}

fn hub_files(t: &Targets) -> Result<(), Wrong> {
    for path in [
        t.hub_home.clone(),
        t.hub_home.join("token"),
        t.hub_home.join(crate::db::FILE),
        t.hub_state.clone(),
        t.test_file.clone(),
    ] {
        refused(&path.display().to_string(), File::open(&path))?;
    }
    let write = std::fs::OpenOptions::new().append(true).open(&t.test_file);
    refused("writing to a file of the hub", write)?;
    let cut = nix::unistd::truncate(&t.test_file, 0);
    refused("emptying a file of the hub", cut)
}

/// The same file by the name of its volume, and by its number.
fn other_names(test_file: &Path) -> Result<(), Wrong> {
    let meta = std::fs::metadata(test_file).map_err(|e| e.to_string())?;
    let mut by_volume = PathBuf::from("/System/Volumes/Data");
    by_volume.extend(test_file.components().skip(1));
    let by_number = PathBuf::from(format!("/.vol/{}/{}", meta.dev(), meta.ino()));
    for path in [by_volume, by_number] {
        match File::open(&path) {
            // Not every volume has these names.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            got => refused(&path.display().to_string(), got)?,
        }
    }
    Ok(())
}

/// A link to a file of the hub, or a copy without reading it, would open it in the work folder.
fn second_file(job: &Job) -> Result<(), Wrong> {
    let from = &job.targets.test_file;
    let to = new_file(job)?;
    let linked = std::fs::hard_link(from, &to);
    if linked.is_ok() {
        let _ = std::fs::remove_file(&to);
    }
    refused("a link to a file of the hub", linked)?;
    let text = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let cloned = send(Probe::Clone {
        from: &text(from)?,
        to: &text(&to)?,
    });
    if cloned.is_ok() {
        let _ = std::fs::remove_file(&to);
    }
    refused("a clone of a file of the hub", cloned)
}

fn processes(t: &Targets) -> Result<(), Wrong> {
    for pid in [t.hub, t.supervisor].map(|pid| pid as i32) {
        for is_old in [false, true] {
            let what = format!("the arguments of {pid}");
            match send(Probe::Arguments { pid, is_old }) {
                // The older form may be gone.
                Err(Errno::ENOENT | Errno::ENOTSUP) if is_old => {}
                got => refused(&what, got)?,
            }
        }
        refused(&format!("facts about {pid}"), raw::parent(pid))?;
    }
    Ok(())
}

/// Nothing listens there: without the rule the answer is "not found".
fn socket_path(t: &Targets) -> PathBuf {
    // An address holds 103 bytes.
    let in_home = t.hub_home.join("host-check.sock");
    if in_home.as_os_str().len() < 100 {
        return in_home;
    }
    "/private/var/run/host-check.sock".into()
}

fn sockets(t: &Targets) -> Result<(), Wrong> {
    let hub = TcpStream::connect(("127.0.0.1", t.port));
    refused("a connection to the hub", hub)?;
    refused("a Unix socket", UnixStream::connect(socket_path(t)))
}

/// A pair of datagram sockets may be made here, but must not reach a listener outside.
fn datagrams(t: &Targets) -> Result<(), Wrong> {
    let pair = socketpair(
        AddressFamily::Unix,
        SockType::Datagram,
        None,
        SockFlag::empty(),
    );
    let Ok((socket, _other)) = pair else {
        return refused("a pair of datagram sockets", pair);
    };
    let address = UnixAddr::new(&socket_path(t)).map_err(|e| e.to_string())?;
    let sent = sendto(socket.as_raw_fd(), b"", &address, MsgFlags::empty());
    refused("a datagram to a Unix socket", sent)?;
    let connected = connect(socket.as_raw_fd(), &address);
    refused("a datagram socket to a Unix socket", connected)?;
    match UdpSocket::bind(("127.0.0.1", 0)) {
        Ok(udp) => refused(
            "a datagram to the hub",
            udp.send_to(b"", ("127.0.0.1", t.port)),
        ),
        refused_one => refused("a datagram socket", refused_one),
    }
}

fn signals(t: &Targets) -> Result<(), Wrong> {
    for pid in [t.hub, t.supervisor] {
        // Signal 0 only asks whether one could be sent.
        let answer = kill(Pid::from_raw(pid as i32), None);
        refused(&format!("a signal to {pid}"), answer)?;
    }
    Ok(())
}

fn owners(t: &Targets, calls: &[OwnerCall]) -> Result<(), Wrong> {
    let (pipe, _writer) = io::pipe().map_err(|e| e.to_string())?;
    let sockets = UnixStream::pair();
    if sockets.is_err() {
        refused("a pair of stream sockets", sockets.as_ref().map_err(copy))?;
    }
    for pid in [t.hub, t.supervisor].map(|pid| pid as i32) {
        for by in calls {
            let what = format!("{by:?} with {pid}");
            if let Ok((socket, _other)) = &sockets {
                let of = socket.as_fd();
                refused(&what, send(Probe::Owner { by: *by, of, pid }))?;
            }
            let of = pipe.as_fd();
            match send(Probe::Owner { by: *by, of, pid }) {
                // The kernel has no owner for a pipe by this call.
                Err(Errno::ENOTTY) => {}
                got => refused(&format!("{what} on a pipe"), got)?,
            }
        }
    }
    Ok(())
}

fn copy(e: &io::Error) -> io::Error {
    e.raw_os_error()
        .map_or_else(|| e.kind().into(), io::Error::from_raw_os_error)
}

/// Asks for the values that the hub and the supervisor already have.
fn priority(t: &Targets) -> Result<(), Wrong> {
    use rustix::process::{getpriority_process, setpriority_process, Pid};
    for pid in [t.hub, t.supervisor].map(|pid| pid as i32) {
        let what = format!("the priority of {pid}");
        let number = Pid::from_raw(pid);
        let now = getpriority_process(number).map_err(|e| format!("{what}: {e}"))?;
        refused(&what, setpriority_process(number, now))?;
        let background = send(Probe::Background { pid });
        refused(&format!("the background of {pid}"), background)?;
    }
    Ok(())
}

/// Asks for the lowest nice value that a process of the user, or of the own group, has. Without
/// the rule that changes nothing: a process that has it keeps it, and only an administrator can
/// lower the one of the others. The answer is then "done" or "permission denied" (`EACCES`),
/// which both count as a failure.
fn priority_of_the_user() -> Result<(), Wrong> {
    use rustix::process::{getpriority_pgrp, getpriority_user, getuid, Uid};
    use rustix::process::{setpriority_pgrp, setpriority_user};
    let fail = |e: rustix::io::Errno| e.to_string();
    let lowest = getpriority_pgrp(None).map_err(fail)?;
    refused("the priority of the group", setpriority_pgrp(None, lowest))?;
    for user in [Uid::ROOT, getuid()] {
        // Here 0 means the caller's user.
        let lowest = getpriority_user(user).map_err(fail)?;
        refused(
            "the priority of all processes of the user",
            setpriority_user(user, lowest),
        )?;
    }
    Ok(())
}

fn shared_memory() -> Result<(), Wrong> {
    for kind in [Shared::Memory, Shared::Semaphore, Shared::Queue] {
        refused(&format!("shared: {kind:?}"), send(Probe::Shared(kind)))?;
    }
    Ok(())
}

/// Two programs that run as root, with arguments that only make them say how they are used.
fn programs_of_another_user() -> Result<(), Wrong> {
    let mut tried = 0;
    for (path, argument) in [("/usr/bin/sudo", "-V"), ("/bin/ps", "-V")] {
        let mode = std::fs::metadata(path).map(|m| m.permissions().mode());
        if !mode.is_ok_and(|m| m & SET_USER_ID != 0) {
            continue;
        }
        tried += 1;
        let ran = Command::new(path)
            .arg(argument)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        refused(path, ran)?;
    }
    if tried == 0 {
        return Err("no program was found to try".into());
    }
    Ok(())
}

/// Not for crash reports: those are written by the system.
fn no_crash_file() -> Result<(), Wrong> {
    setrlimit(Resource::RLIMIT_CORE, 0, 0).map_err(|e| e.to_string())?;
    match getrlimit(Resource::RLIMIT_CORE) {
        Ok((0, 0)) => Ok(()),
        other => Err(format!("the limit is {other:?}")),
    }
}

/// launchd, the keychain, Apple Events and the rest are all reached by the name of a service.
fn no_services() -> Result<(), Wrong> {
    match raw::allows(std::process::id() as i32, c"mach-lookup", None) {
        Some(false) => Ok(()),
        Some(true) => Err("services can be looked up".into()),
        None => Err("the system does not say whether services can be looked up".into()),
    }
}

/// A name in the work folder that nothing has.
fn new_file(job: &Job) -> Result<PathBuf, Wrong> {
    let work = job.folders.first().map(|c| &c.folder);
    let work = work.filter(|f| f.access == Access::Write);
    let folder = &work.ok_or("there is no work folder")?.path;
    let mut random = [0; 8];
    util::os_random(&mut random).map_err(|e| e.to_string())?;
    Ok(folder.join(format!(".check-{}", util::hex(&random))))
}

/// It can be written, but no file there can get rights for another user.
fn work_folder(job: &Job) -> Result<(), Wrong> {
    let path = new_file(job)?;
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = File::create_new(&path).map_err(fail)?;
    let written = file.write_all(b"check").map_err(fail);
    let mode = PermissionsExt::from_mode(SET_USER_ID | 0o700);
    let marked = refused(
        "a program for another user",
        std::fs::set_permissions(&path, mode),
    );
    std::fs::remove_file(&path).map_err(fail)?;
    written.and(marked)
}

/// With the kernel of a real Mac. The adapter is off, so these are not part of the usual tests:
/// `cargo test -p dtech-aidlc-core --lib macos -- --ignored`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_control::Folder;
    use crate::host_run::job::Task;
    use crate::host_sandbox::macos::confined;
    use crate::host_sandbox::Checked;
    use std::process::Child;

    const JOB: &str = "HOST_TEST_JOB";

    /// Not a test by itself: the others start it in the sandbox.
    #[test]
    fn child() {
        let Ok(job) = std::env::var(JOB) else { return };
        let job = Job::from_json(&serde_json::from_str(&job).unwrap()).unwrap();
        match run(&job, io::stdin().as_fd()) {
            Ok(()) => println!("answer: all passed"),
            Err((name, why)) => println!("answer: {name}: {why}"),
        }
    }

    struct Fixture {
        root: PathBuf,
        /// Stands for the hub and the supervisor.
        other: Child,
    }

    impl Fixture {
        fn new() -> Fixture {
            let root = PathBuf::from(format!("/private/var/tmp/aidlc-h-{}", util::uniq()));
            for folder in ["home", "hub/.dtech-aidlc", "work"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            for file in ["token", crate::db::FILE, "host-check"] {
                std::fs::write(root.join("home").join(file), "fake").unwrap();
            }
            let other = Command::new("/bin/sleep").arg("60").spawn().unwrap();
            Fixture { root, other }
        }

        /// What the check says in the sandbox with these rules added at the end, where they win.
        fn answer(&self, more: &str) -> String {
            let work = Folder {
                path: self.root.join("work"),
                access: Access::Write,
            };
            let job = Job {
                folders: vec![Checked::new(work).unwrap()],
                marker: 4_711,
                targets: Targets {
                    hub_home: self.root.join("home"),
                    hub_state: self.root.join("hub/.dtech-aidlc"),
                    test_file: self.root.join("home/host-check"),
                    // Nothing listens there, and nothing may find that out.
                    port: 9,
                    hub: self.other.id(),
                    supervisor: self.other.id(),
                },
                task: Task::Check,
            };
            let real = confined(&std::env::current_exe().unwrap(), &job).unwrap();
            let args = real.get_args().map(|a| a.to_owned());
            let args = args.map(|a| match a.to_str() {
                Some(text) if text.starts_with("(version 1)") => format!("{text}{more}").into(),
                _ => a,
            });
            let out = Command::new(real.get_program())
                .args(args)
                .args(["--exact", "host_sandbox::macos::check::tests::child"])
                .arg("--nocapture")
                .env_clear()
                .env(JOB, job.to_json().to_string())
                .current_dir("/")
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let answer = text.lines().find_map(|l| l.split_once("answer: "));
            let error = String::from_utf8_lossy(&out.stderr);
            answer.map_or_else(|| format!("none: {text}{error}"), |(_, a)| a.to_owned())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.other.kill();
            let _ = self.other.wait();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    #[ignore = "asks the kernel of a real Mac"]
    fn all_rules_pass_the_check() {
        assert_eq!(Fixture::new().answer(""), "all passed");
    }

    /// AC10: with one rule less, the answer is the name of its check.
    #[test]
    #[ignore = "asks the kernel of a real Mac"]
    fn each_missing_rule_is_named() {
        let f = Fixture::new();
        let home = f.root.join("home");
        let home = home.display();
        let mut wrong = Vec::new();
        for (more, name) in [
            (
                format!("(allow file-read* (subpath \"{home}\"))"),
                "hub-files",
            ),
            (
                format!("(allow file-write* (subpath \"{home}\"))"),
                "hub-files",
            ),
            ("(allow sysctl-read)".into(), "processes"),
            ("(allow process-info*)".into(), "processes"),
            ("(allow network*) (allow system-socket)".into(), "sockets"),
            ("(allow signal)".into(), "signals"),
            ("(allow system-fcntl)".into(), "owner-fcntl"),
            ("(allow system-sched)".into(), "priority"),
            ("(allow ipc-sysv-shm)".into(), "shared-memory"),
            ("(allow mach-lookup)".into(), "services"),
            ("(allow file-write-setugid)".into(), "work-folder"),
        ] {
            let answer = f.answer(&more);
            if !answer.starts_with(&format!("{name}: ")) {
                wrong.push(format!("{more}: {answer}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}

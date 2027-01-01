//! What no safe interface can ask macOS: the probes of the check from the inside, and the search
//! for the processes of a command.
//!
//! This is the only `unsafe` code of the macOS sandbox. A caller can only choose one of the
//! questions below. Every argument is an integer, null, a text that ends with zero, or a pointer
//! to a buffer of this module that lives until the call returns. No probe changes anything of
//! another process when a rule is missing.

use nix::errno::Errno;
use nix::libc::{self, c_char, c_int, c_void};
use std::ffi::CStr;
use std::mem::{size_of, size_of_val, MaybeUninit};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::ptr::null_mut;

/// One try of the check.
#[derive(Clone, Copy, Debug)]
pub enum Probe<'a> {
    /// `F_SETOWN`, `FIOSETOWN` or `SIOCSPGRP` on the caller's own descriptor. No signal is armed.
    Owner {
        by: OwnerCall,
        of: BorrowedFd<'a>,
        pid: i32,
    },
    /// The arguments and the environment of a process: `kern.procargs2`, or the older form.
    Arguments { pid: i32, is_old: bool },
    /// Puts a process in the background, or not, as it is already.
    Background { pid: i32 },
    /// New shared memory, semaphore or queue. What is made is removed at once.
    Shared(Shared),
    /// A second file with the content of the first.
    Clone { from: &'a CStr, to: &'a CStr },
}

#[derive(Clone, Copy, Debug)]
pub enum OwnerCall {
    Fcntl,
    IoctlFio,
    IoctlSioc,
}

#[derive(Clone, Copy, Debug)]
pub enum Shared {
    Memory,
    Semaphore,
    Queue,
}

/// `_IOW('s', 8, int)`.
const SIOCSPGRP: libc::c_ulong = 0x8004_7308;

/// Sends the probe and returns what the kernel answered.
pub fn send(probe: Probe) -> Result<(), Errno> {
    match probe {
        Probe::Owner { by, of, pid } => {
            let fd = of.as_raw_fd();
            // SAFETY: `fd` is open as long as `of` lives. The third argument is an integer for
            // `fcntl` and a pointer to a local integer, which the kernel only reads, for `ioctl`.
            let answer = unsafe {
                match by {
                    OwnerCall::Fcntl => libc::fcntl(fd, libc::F_SETOWN, pid),
                    OwnerCall::IoctlFio => libc::ioctl(fd, libc::FIOSETOWN, &raw const pid),
                    OwnerCall::IoctlSioc => libc::ioctl(fd, SIOCSPGRP, &raw const pid),
                }
            };
            Errno::result(answer).map(drop)
        }
        Probe::Arguments { pid, is_old } => {
            let what = if is_old {
                libc::KERN_PROCARGS
            } else {
                libc::KERN_PROCARGS2
            };
            let mut name = [libc::CTL_KERN, what, pid];
            let mut buffer = [0u8; 4096];
            let mut size = size_of_val(&buffer);
            // SAFETY: the name has the given length, and the kernel writes at most `size` bytes
            // to the buffer. Nothing is set: the new value is null.
            let answer = unsafe {
                libc::sysctl(
                    name.as_mut_ptr(),
                    name.len() as libc::c_uint,
                    buffer.as_mut_ptr().cast(),
                    &raw mut size,
                    null_mut(),
                    0,
                )
            };
            Errno::result(answer).map(drop)
        }
        Probe::Background { pid } => {
            let who = pid as libc::id_t;
            Errno::clear();
            // SAFETY: only integers.
            let now = unsafe { libc::getpriority(libc::PRIO_DARWIN_PROCESS, who) };
            if now == -1 && Errno::last_raw() != 0 {
                return Err(Errno::last());
            }
            let same = if now == 0 { 0 } else { libc::PRIO_DARWIN_BG };
            // SAFETY: only integers.
            let answer = unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, who, same) };
            Errno::result(answer).map(drop)
        }
        Probe::Shared(kind) => shared(kind),
        Probe::Clone { from, to } => {
            // SAFETY: both are texts that end with zero and outlive the call.
            let answer = unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) };
            Errno::result(answer).map(drop)
        }
    }
}

fn shared(kind: Shared) -> Result<(), Errno> {
    const OWN: c_int = 0o600;
    // The `libc` crate has no declaration of these two for macOS.
    extern "C" {
        fn msgget(key: libc::key_t, flags: c_int) -> c_int;
        fn msgctl(id: c_int, command: c_int, buffer: *mut c_void) -> c_int;
    }
    // SAFETY: only integers and null, which these calls take for "remove". The number that is
    // removed is the one that was just made.
    unsafe {
        match kind {
            Shared::Memory => {
                let id = Errno::result(libc::shmget(libc::IPC_PRIVATE, 4096, OWN))?;
                libc::shmctl(id, libc::IPC_RMID, null_mut());
            }
            Shared::Semaphore => {
                let id = Errno::result(libc::semget(libc::IPC_PRIVATE, 1, OWN))?;
                libc::semctl(id, 0, libc::IPC_RMID);
            }
            Shared::Queue => {
                let id = Errno::result(msgget(libc::IPC_PRIVATE, OWN))?;
                msgctl(id, libc::IPC_RMID, null_mut());
            }
        }
    }
    Ok(())
}

/// The numbers of all processes.
pub fn processes() -> Vec<i32> {
    // Room for those that start meanwhile.
    const MORE: usize = 512;
    let mut room = MORE;
    loop {
        let mut all = vec![0i32; room];
        let bytes = c_int::try_from(size_of_val(all.as_slice())).unwrap_or(c_int::MAX);
        // SAFETY: the kernel writes at most `bytes` bytes, which is the size of the buffer.
        let count = unsafe { libc::proc_listallpids(all.as_mut_ptr().cast(), bytes) };
        let count = usize::try_from(count).unwrap_or(0);
        if count < all.len() {
            all.truncate(count);
            all.retain(|pid| *pid > 0);
            return all;
        }
        room += MORE;
    }
}

/// The parent of a process that still runs and that this user may look at.
pub fn parent(pid: i32) -> Result<i32, Errno> {
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = size_of::<libc::proc_bsdinfo>() as c_int;
    // SAFETY: the buffer has the given size, which is the one of this kind of answer.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written <= 0 {
        return Err(Errno::last());
    }
    if written < size {
        return Err(Errno::EIO);
    }
    // SAFETY: the kernel has written all of it, and each field is an integer.
    let info = unsafe { info.assume_init() };
    if info.pbi_status == libc::SZOMB {
        return Err(Errno::ESRCH);
    }
    Ok(info.pbi_ppid as i32)
}

/// The numbers of the open descriptors of this process.
pub fn descriptors() -> Result<Vec<i32>, Errno> {
    // More than a program that has just started can have.
    const MOST: usize = 1024;
    let mut all: Vec<libc::proc_fdinfo> = Vec::with_capacity(MOST);
    let one = size_of::<libc::proc_fdinfo>();
    // SAFETY: the kernel writes at most the given number of bytes, for which there is room.
    let written = unsafe {
        libc::proc_pidinfo(
            std::process::id() as i32,
            libc::PROC_PIDLISTFDS,
            0,
            all.as_mut_ptr().cast(),
            (MOST * one) as c_int,
        )
    };
    let count = usize::try_from(written).unwrap_or(0) / one;
    if count == 0 {
        return Err(Errno::last());
    }
    if count >= MOST {
        return Err(Errno::EMFILE);
    }
    // SAFETY: the kernel has written this many whole entries of integers.
    unsafe { all.set_len(count) };
    Ok(all.iter().map(|fd| fd.proc_fd).collect())
}

type SandboxCheck = unsafe extern "C" fn(libc::pid_t, *const c_char, c_int, ...) -> c_int;

/// Whether the sandbox of `pid` lets it do `operation` on `path`, or at all. True for a process
/// without a sandbox; `None` when the system does not say.
pub fn allows(pid: i32, operation: &CStr, path: Option<&CStr>) -> Option<bool> {
    const NO_FILTER: c_int = 0;
    const PATH: c_int = 1;
    // Looked up while running: Apple does not document it, and a program that is linked to a
    // function that is gone would not start at all.
    // SAFETY: a text that ends with zero.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    if found.is_null() {
        return None;
    }
    // SAFETY: Apple has no public header for it. This is the type that Chromium declares:
    // `int sandbox_check(pid_t, const char *, enum sandbox_filter_type, ...)`.
    let check = unsafe { std::mem::transmute::<*mut c_void, SandboxCheck>(found) };
    // SAFETY: the texts end with zero and outlive the call. The kind of the filter says whether
    // there is a fourth argument. The function only answers.
    let answer = unsafe {
        match path {
            Some(path) => check(pid, operation.as_ptr(), PATH, path.as_ptr()),
            None => check(pid, operation.as_ptr(), NO_FILTER),
        }
    };
    match answer {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

//! The probes of the check from the inside that no safe interface can send: a high bit in a 32-bit
//! argument, a number the kernel does not know, an x32 number, an owner that is not a descriptor.
//! They are just what a command could send, so the check must try them. And one call that no safe
//! interface offers for descriptors that this program did not open itself:
//! [`keep_descriptors_to_this_process`].
//!
//! This is the only `unsafe` code of the Linux sandbox: two calls. The first sends the probes. A
//! caller can only choose one of the probes below. Every argument is an integer, null, or a
//! pointer to a buffer of this module that lives until the call returns. None of the probes
//! changes anything when a rule is missing, or it changes only the caller. Product code outside
//! the check does not use them. The second call has fixed arguments and is made before each start
//! of `host-inner`.

use nix::errno::Errno;
use nix::libc;
use std::os::fd::{AsRawFd, BorrowedFd};

/// The kernel ignores it in a 32-bit argument.
pub const HIGH_BIT: u64 = 1 << 32;

/// Number of a process.
pub type Pid = u32;

/// One system call of the check.
#[derive(Clone, Copy, Debug)]
pub enum Probe<'a> {
    /// `socketpair` with this family and type. A pair that is made is closed at once.
    SocketPair {
        family: u64,
        kind: u64,
    },
    /// `F_SETOWN`, `F_SETOWN_EX`, `FIOSETOWN` or `SIOCSPGRP` on the caller's own descriptor. No
    /// signal is armed.
    Owner {
        by: OwnerCall,
        of: BorrowedFd<'a>,
        pid: Pid,
        high: bool,
    },
    /// The nice value of a process, as `20 - nice`.
    Priority {
        pid: Pid,
    },
    /// `setpriority`, with the value as `20 - nice`.
    SetPriority {
        which: u64,
        who: u64,
        value: i64,
    },
    /// The disk priority of the caller.
    DiskPriority,
    SetDiskPriority {
        which: u64,
        who: u64,
        value: i64,
    },
    /// `futex` with this operation, on a word that says that the caller holds the lock.
    LockHeldByCaller {
        operation: u64,
    },
    InotifyInit,
    IoSetup,
    /// A number that this kernel may not know, without arguments.
    Number(UnknownNumber),
    /// `PR_GET_SECCOMP`.
    FilterMode,
    /// `setrlimit` (`by_process: false`) or `prlimit64` on the caller, both limits to `value`.
    SetLimit {
        by_process: bool,
        resource: u64,
        value: u64,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum OwnerCall {
    Fcntl,
    FcntlEx,
    IoctlFio,
    IoctlSioc,
}

/// Numbers that must be refused although no call has them, or no reviewed one.
#[derive(Clone, Copy, Debug)]
pub enum UnknownNumber {
    /// In a gap of both tables.
    Gap,
    /// The last reviewed one.
    Last,
    /// The first after it.
    AfterLast,
    /// `getpid` of x32. On aarch64 it is only a number that is too high.
    X32,
}

impl UnknownNumber {
    fn number(self) -> libc::c_long {
        match self {
            UnknownNumber::Gap => 400,
            UnknownNumber::Last => 472,
            UnknownNumber::AfterLast => 473,
            UnknownNumber::X32 => 0x4000_0000 + 39,
        }
    }
}

/// Sends the probe and returns what the kernel answered.
pub fn send(probe: Probe) -> Result<i64, Errno> {
    match probe {
        Probe::SocketPair { family, kind } => {
            let mut pair = [-1i32; 2];
            let made = call(
                libc::SYS_socketpair,
                [family, kind, 0, address(&mut pair), 0],
            );
            if made.is_ok() {
                for fd in pair {
                    // The number is one the kernel has just given to this function.
                    let _ = call(libc::SYS_close, [fd as u64, 0, 0, 0, 0]);
                }
            }
            made
        }
        Probe::Owner { by, of, pid, high } => {
            let fd = of.as_raw_fd() as u64;
            let high = if high { HIGH_BIT } else { 0 };
            let mut number = pid as i32;
            // `struct f_owner_ex`: F_OWNER_PID and the process.
            let mut owner = [1i32, pid as i32];
            let (which, command, argument) = match by {
                OwnerCall::Fcntl => (libc::SYS_fcntl, 8, u64::from(pid)),
                OwnerCall::FcntlEx => (libc::SYS_fcntl, 15, address(&mut owner)),
                OwnerCall::IoctlFio => (libc::SYS_ioctl, 0x8901, address(&mut number)),
                OwnerCall::IoctlSioc => (libc::SYS_ioctl, 0x8902, address(&mut number)),
            };
            call(which, [fd, command | high, argument, 0, 0])
        }
        Probe::Priority { pid } => call(libc::SYS_getpriority, [0, pid.into(), 0, 0, 0]),
        Probe::SetPriority { which, who, value } => {
            let nice = 20 - value;
            call(libc::SYS_setpriority, [which, who, nice as u64, 0, 0])
        }
        Probe::DiskPriority => call(libc::SYS_ioprio_get, [1, 0, 0, 0, 0]),
        Probe::SetDiskPriority { which, who, value } => {
            call(libc::SYS_ioprio_set, [which, who, value as u64, 0, 0])
        }
        Probe::LockHeldByCaller { operation } => {
            let mut word = call(libc::SYS_gettid, [0; 5])? as u32;
            call(libc::SYS_futex, [address(&mut word), operation, 0, 0, 0])
        }
        Probe::InotifyInit => {
            let fd = call(libc::SYS_inotify_init1, [0; 5])?;
            call(libc::SYS_close, [fd as u64, 0, 0, 0, 0])
        }
        Probe::IoSetup => {
            let mut context = 0u64;
            let made = call(libc::SYS_io_setup, [1, address(&mut context), 0, 0, 0]);
            if made.is_ok() {
                let _ = call(libc::SYS_io_destroy, [context, 0, 0, 0, 0]);
            }
            made
        }
        Probe::Number(unknown) => call(unknown.number(), [0; 5]),
        Probe::FilterMode => call(libc::SYS_prctl, [21, 0, 0, 0, 0]),
        Probe::SetLimit {
            by_process,
            resource,
            value,
        } => {
            // `struct rlimit64`: the soft and the hard limit.
            let mut limit = [value; 2];
            let limit = address(&mut limit);
            if by_process {
                call(libc::SYS_prlimit64, [0, resource, limit, 0, 0])
            } else {
                call(libc::SYS_setrlimit, [resource, limit, 0, 0, 0])
            }
        }
    }
}

/// Marks every descriptor above 2 to close at the next `exec`, so that a program started from here
/// gets only what it is given. What the parent of the hub left open is in no list of the hub.
pub fn keep_descriptors_to_this_process() -> Result<(), Errno> {
    const FIRST: libc::c_uint = 3;
    const LAST: libc::c_uint = libc::c_uint::MAX;
    // SAFETY: `close_range` takes three integers and touches no memory. With this flag it closes
    // nothing: every descriptor that is open stays open and usable in this process, whoever owns
    // it. Only a later `exec` closes them, in the process that calls it.
    let answer = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            FIRST,
            LAST,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    Errno::result(answer).map(drop)
}

/// The address of a buffer of the caller, which outlives the call it is for.
fn address<T>(buffer: &mut T) -> u64 {
    std::ptr::from_mut(buffer) as u64
}

fn call(number: libc::c_long, a: [u64; 5]) -> Result<i64, Errno> {
    // SAFETY: only `send` calls this. Each argument is an integer, or the address of a local
    // buffer of `send` that has the size the kernel reads or writes for that call and is alive
    // until it returns. No call here changes memory in another way, and a descriptor that is
    // closed was opened by the same probe.
    let answer = unsafe { libc::syscall(number, a[0], a[1], a[2], a[3], a[4], 0u64) };
    Errno::result(answer)
}

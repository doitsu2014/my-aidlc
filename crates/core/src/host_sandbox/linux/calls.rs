//! Every system call up to number 472 (Linux 7.4) and what a host command may do with it. The
//! filter (`filter`) is built from this table and nothing else. It is plain data: a call that is
//! not here is refused, so one that a newer kernel adds stays closed until a person has judged it.

use Class::{Allow, If, NotImplemented, NotPermitted, NotSupported};

/// The highest number that was judged.
pub const LAST: u32 = 472;

/// What the filter answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Class {
    Allow,
    /// Allowed when the arguments fit, else refused.
    If(Condition),
    /// `EPERM`.
    NotPermitted,
    /// `EOPNOTSUPP`: also refused, but a program that can do without the call then goes on.
    NotSupported,
    /// `ENOSYS`: libc then uses the older call, which the filter can judge.
    NotImplemented,
}

/// What the arguments must be. A field is the position of an argument.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    /// `PRIO_PROCESS` and 0: only the caller.
    OwnPriority,
    /// `IOPRIO_WHO_PROCESS` and 0: only the caller.
    OwnDiskPriority,
    /// Process number 0: the caller.
    OwnProcess,
    /// Process number 0, and neither the marker nor the crash limit.
    OwnLimitsByProcess,
    /// Neither the marker nor the crash limit.
    OwnLimits,
    /// `AF_UNIX` and `SOCK_STREAM`.
    StreamPair,
    /// The address pointer is null.
    NoAddress,
    /// Not access mode 3, `O_TRUNC` only for writing, and no set-id bit in a new file.
    OpenFlags { flags: u8, mode: u8 },
    /// No set-id bit.
    FileMode { mode: u8 },
    /// A file or a pipe without a set-id bit.
    NodeMode { mode: u8 },
    /// The path pointer is null: an open file.
    NoPath,
    /// No namespace, other parent or tracing.
    CloneFlags,
    /// No priority inheritance.
    FutexOperation,
    /// One of [`FCNTL_COMMANDS`].
    FcntlCommand,
    /// One of [`IOCTL_REQUESTS`].
    IoctlRequest,
    /// One of [`PRCTL_OPTIONS`].
    PrctlOption,
}

/// One system call.
#[derive(Clone, Copy, Debug)]
pub struct Call {
    pub name: &'static str,
    pub x86_64: u32,
    /// `None`: the architecture does not have it.
    pub aarch64: Option<u32>,
    pub class: Class,
    /// Why it has this class, for the person who reviews the table.
    pub reason: &'static str,
}

const fn call(
    name: &'static str,
    x86_64: u32,
    aarch64: Option<u32>,
    class: Class,
    reason: &'static str,
) -> Call {
    Call {
        name,
        x86_64,
        aarch64,
        class,
        reason,
    }
}

/// An allowed value of an argument: name, value, reason.
pub type Named = (&'static str, u32, &'static str);

/// The `prctl` options a command may use. All others get `EINVAL`.
pub const PRCTL_OPTIONS: &[Named] = &[
    ("PR_SET_PDEATHSIG", 1, "a signal the caller itself gets"),
    ("PR_GET_PDEATHSIG", 2, "reads a setting of the caller"),
    ("PR_GET_DUMPABLE", 3, "reads a setting of the caller"),
    (
        "PR_SET_DUMPABLE",
        4,
        "the marker is found also when it is off",
    ),
    ("PR_GET_KEEPCAPS", 7, "reads a setting of the caller"),
    ("PR_SET_NAME", 15, "the name of the caller's own thread"),
    ("PR_GET_NAME", 16, "reads a setting of the caller"),
    ("PR_GET_SECCOMP", 21, "reads a setting of the caller"),
    ("PR_CAPBSET_READ", 23, "reads a setting of the caller"),
    ("PR_GET_SECUREBITS", 27, "reads a setting of the caller"),
    (
        "PR_SET_TIMERSLACK",
        29,
        "how exact the caller's own timers are",
    ),
    ("PR_GET_TIMERSLACK", 30, "reads a setting of the caller"),
    (
        "PR_SET_CHILD_SUBREAPER",
        36,
        "adopts only the caller's own descendants; the marker still finds them",
    ),
    (
        "PR_GET_CHILD_SUBREAPER",
        37,
        "reads a setting of the caller",
    ),
    (
        "PR_SET_NO_NEW_PRIVS",
        38,
        "can only be turned on, and is on",
    ),
    ("PR_GET_NO_NEW_PRIVS", 39, "reads a setting of the caller"),
    ("PR_GET_TID_ADDRESS", 40, "reads a setting of the caller"),
    (
        "PR_SET_THP_DISABLE",
        41,
        "page size of the caller's own memory",
    ),
    ("PR_GET_THP_DISABLE", 42, "reads a setting of the caller"),
    (
        "PR_GET_SPECULATION_CTRL",
        52,
        "reads a setting of the caller",
    ),
    (
        "PR_SET_VMA",
        0x5356_4d41,
        "a name for the caller's own memory",
    ),
    (
        "PR_GET_AUXV",
        0x4155_5856,
        "copies the caller's own start data",
    ),
];

/// The `fcntl` commands a command may use. None of them sets an owner, a signal, a lease or a
/// watch on a folder.
pub const FCNTL_COMMANDS: &[Named] = &[
    ("F_DUPFD", 0, "copies a descriptor"),
    ("F_GETFD", 1, "reads flags"),
    ("F_SETFD", 2, "sets close-on-exec"),
    ("F_GETFL", 3, "reads flags"),
    (
        "F_SETFL",
        4,
        "sets flags; O_ASYNC needs an owner, which cannot be set",
    ),
    ("F_GETLK", 5, "reads a lock"),
    ("F_SETLK", 6, "locks a file that could be opened"),
    ("F_SETLKW", 7, "locks a file that could be opened"),
    ("F_GETOWN", 9, "reads the owner"),
    ("F_GETSIG", 11, "reads the signal"),
    ("F_GETOWN_EX", 16, "reads the owner"),
    ("F_OFD_GETLK", 36, "reads a lock"),
    ("F_OFD_SETLK", 37, "locks a file that could be opened"),
    ("F_OFD_SETLKW", 38, "locks a file that could be opened"),
    ("F_GETLEASE", 1025, "reads a lease"),
    ("F_DUPFD_CLOEXEC", 1030, "copies a descriptor"),
    ("F_SETPIPE_SZ", 1031, "the size of a pipe the caller holds"),
    ("F_GETPIPE_SZ", 1032, "reads the size of a pipe"),
    ("F_ADD_SEALS", 1033, "seals a file in memory"),
    ("F_GET_SEALS", 1034, "reads the seals"),
];

/// The `ioctl` requests a command may use. None of them is for a terminal's input, an owner or
/// the attributes of a file.
pub const IOCTL_REQUESTS: &[Named] = &[
    ("TCGETS", 0x5401, "asks whether it is a terminal"),
    ("TIOCGWINSZ", 0x5413, "reads the size of a terminal"),
    ("FIONREAD", 0x541B, "how much can be read"),
    ("FIONBIO", 0x5421, "sets a flag of the descriptor"),
    ("FIONCLEX", 0x5450, "sets a flag of the descriptor"),
    ("FIOCLEX", 0x5451, "sets a flag of the descriptor"),
    ("FIOQSIZE", 0x5460, "reads the size"),
    ("FIGETBSZ", 2, "reads the block size"),
    ("FS_IOC_GETFLAGS", 0x8008_6601, "reads the attributes"),
    ("FS_IOC_FIEMAP", 0xC020_660B, "reads where a file is stored"),
    (
        "FICLONE",
        0x4004_9409,
        "copies into a file that is open for writing",
    ),
    (
        "FICLONERANGE",
        0x4020_940D,
        "copies into a file that is open for writing",
    ),
];

/// The table, by x86_64 number.
#[rustfmt::skip]
pub const CALLS: &[Call] = &[
    call("read", 0, Some(63), Allow, "only a descriptor the caller holds"),
    call("write", 1, Some(64), Allow, "only a descriptor the caller holds"),
    call("open", 2, None, If(Condition::OpenFlags { flags: 1, mode: 2 }), "access mode 3 and O_TRUNC empty a file that Landlock 1 closes"),
    call("close", 3, Some(57), Allow, "only a descriptor the caller holds"),
    call("stat", 4, None, Allow, "shows only facts about a path, which the spec accepts"),
    call("fstat", 5, Some(80), Allow, "only a descriptor the caller holds"),
    call("lstat", 6, None, Allow, "shows only facts about a path, which the spec accepts"),
    call("poll", 7, None, Allow, "waits on descriptors the caller holds"),
    call("lseek", 8, Some(62), Allow, "only a descriptor the caller holds"),
    call("mmap", 9, Some(222), Allow, "only the caller's own memory"),
    call("mprotect", 10, Some(226), Allow, "only the caller's own memory"),
    call("munmap", 11, Some(215), Allow, "only the caller's own memory"),
    call("brk", 12, Some(214), Allow, "only the caller's own memory"),
    call("rt_sigaction", 13, Some(134), Allow, "only the caller's own signals and handlers"),
    call("rt_sigprocmask", 14, Some(135), Allow, "only the caller's own signals and handlers"),
    call("rt_sigreturn", 15, Some(139), Allow, "only the caller's own signals and handlers"),
    call("ioctl", 16, Some(29), If(Condition::IoctlRequest), "an owner outside gets a signal; a terminal takes typed text"),
    call("pread64", 17, Some(67), Allow, "only a descriptor the caller holds"),
    call("pwrite64", 18, Some(68), Allow, "only a descriptor the caller holds"),
    call("readv", 19, Some(65), Allow, "only a descriptor the caller holds"),
    call("writev", 20, Some(66), Allow, "only a descriptor the caller holds"),
    call("access", 21, None, Allow, "shows only facts about a path, which the spec accepts"),
    call("pipe", 22, None, Allow, "a channel between processes of the action"),
    call("select", 23, None, Allow, "waits on descriptors the caller holds"),
    call("sched_yield", 24, Some(124), Allow, "gives up the processor for a moment"),
    call("mremap", 25, Some(216), Allow, "only the caller's own memory"),
    call("msync", 26, Some(227), Allow, "only the caller's own memory"),
    call("mincore", 27, Some(232), Allow, "only the caller's own memory"),
    call("madvise", 28, Some(233), Allow, "only the caller's own memory"),
    call("shmget", 29, Some(194), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("shmat", 30, Some(196), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("shmctl", 31, Some(195), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("dup", 32, Some(23), Allow, "only a descriptor the caller holds"),
    call("dup2", 33, None, Allow, "only a descriptor the caller holds"),
    call("pause", 34, None, Allow, "only the caller's own signals and handlers"),
    call("nanosleep", 35, Some(101), Allow, "only the caller's own timers"),
    call("getitimer", 36, Some(102), Allow, "only the caller's own timers"),
    call("alarm", 37, None, Allow, "only the caller's own timers"),
    call("setitimer", 38, Some(103), Allow, "only the caller's own timers"),
    call("getpid", 39, Some(172), Allow, "reads facts about the machine or the caller"),
    call("sendfile", 40, Some(71), Allow, "only a descriptor the caller holds"),
    call("socket", 41, Some(198), NotPermitted, "no socket to the outside"),
    call("connect", 42, Some(203), NotPermitted, "no socket to the outside"),
    call("accept", 43, Some(202), NotPermitted, "no socket to the outside"),
    call("sendto", 44, Some(206), If(Condition::NoAddress), "an address could name a listener outside"),
    call("recvfrom", 45, Some(207), Allow, "only on a connected pair: no other socket can be made"),
    call("sendmsg", 46, Some(211), Allow, "only on a connected pair: no other socket can be made"),
    call("recvmsg", 47, Some(212), Allow, "only on a connected pair: no other socket can be made"),
    call("shutdown", 48, Some(210), Allow, "only on a connected pair: no other socket can be made"),
    call("bind", 49, Some(200), NotPermitted, "no socket to the outside"),
    call("listen", 50, Some(201), NotPermitted, "no socket to the outside"),
    call("getsockname", 51, Some(204), Allow, "only on a connected pair: no other socket can be made"),
    call("getpeername", 52, Some(205), Allow, "only on a connected pair: no other socket can be made"),
    call("socketpair", 53, Some(199), If(Condition::StreamPair), "a datagram pair can send to listeners outside"),
    call("setsockopt", 54, Some(208), Allow, "only on a connected pair: no other socket can be made"),
    call("getsockopt", 55, Some(209), Allow, "only on a connected pair: no other socket can be made"),
    call("clone", 56, Some(220), If(Condition::CloneFlags), "a namespace, or a child of the supervisor, would leave the tree"),
    call("fork", 57, None, Allow, "a new process that inherits the rules"),
    call("vfork", 58, None, Allow, "a new process that inherits the rules"),
    call("execve", 59, Some(221), Allow, "runs a program in place of the caller; Landlock decides which, and no_new_privs holds"),
    call("exit", 60, Some(93), Allow, "ends the caller or collects its own children"),
    call("wait4", 61, Some(260), Allow, "ends the caller or collects its own children"),
    call("kill", 62, Some(129), NotPermitted, "signals a process by its number"),
    call("uname", 63, Some(160), Allow, "reads facts about the machine or the caller"),
    call("semget", 64, Some(190), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("semop", 65, Some(193), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("semctl", 66, Some(191), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("shmdt", 67, Some(197), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("msgget", 68, Some(186), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("msgsnd", 69, Some(189), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("msgrcv", 70, Some(188), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("msgctl", 71, Some(187), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("fcntl", 72, Some(25), If(Condition::FcntlCommand), "an owner outside gets a signal; a lease blocks writers"),
    call("flock", 73, Some(32), Allow, "only a descriptor the caller holds"),
    call("fsync", 74, Some(82), Allow, "only a descriptor the caller holds"),
    call("fdatasync", 75, Some(83), Allow, "only a descriptor the caller holds"),
    call("truncate", 76, Some(45), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("ftruncate", 77, Some(46), Allow, "only a descriptor the caller holds"),
    call("getdents", 78, None, Allow, "lists an open folder; Landlock decides which can be opened"),
    call("getcwd", 79, Some(17), Allow, "shows only facts about a path, which the spec accepts"),
    call("chdir", 80, Some(49), Allow, "moves only the caller; Landlock still decides every access"),
    call("fchdir", 81, Some(50), Allow, "moves only the caller; Landlock still decides every access"),
    call("rename", 82, None, Allow, "Landlock decides, by the folder of the path"),
    call("mkdir", 83, None, Allow, "Landlock decides, by the folder of the path"),
    call("rmdir", 84, None, Allow, "Landlock decides, by the folder of the path"),
    call("creat", 85, None, If(Condition::FileMode { mode: 1 }), "a set-user-id program would run with the user's rights for others"),
    call("link", 86, None, Allow, "Landlock decides, by the folder of the path"),
    call("unlink", 87, None, Allow, "Landlock decides, by the folder of the path"),
    call("symlink", 88, None, Allow, "Landlock decides, by the folder of the path"),
    call("readlink", 89, None, Allow, "shows only facts about a path, which the spec accepts"),
    call("chmod", 90, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("fchmod", 91, Some(52), If(Condition::FileMode { mode: 1 }), "a set-user-id program would run with the user's rights for others"),
    call("chown", 92, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("fchown", 93, Some(55), Allow, "own files only; the kernel refuses to give a file away, and a set-user-id bit is dropped"),
    call("lchown", 94, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("umask", 95, Some(166), Allow, "a setting of the caller only"),
    call("gettimeofday", 96, Some(169), Allow, "reads the clock"),
    call("getrlimit", 97, Some(163), Allow, "reads facts about the machine or the caller"),
    call("getrusage", 98, Some(165), Allow, "reads facts about the machine or the caller"),
    call("sysinfo", 99, Some(179), Allow, "reads facts about the machine or the caller"),
    call("times", 100, Some(153), Allow, "reads the clock"),
    call("ptrace", 101, Some(117), NotPermitted, "reads or changes another process"),
    call("getuid", 102, Some(174), Allow, "reads facts about the machine or the caller"),
    call("syslog", 103, Some(116), NotPermitted, "shows the kernel log"),
    call("getgid", 104, Some(176), Allow, "reads facts about the machine or the caller"),
    call("setuid", 105, Some(146), Allow, "only between ids the caller already has: it has no capability"),
    call("setgid", 106, Some(144), Allow, "only between ids the caller already has: it has no capability"),
    call("geteuid", 107, Some(175), Allow, "reads facts about the machine or the caller"),
    call("getegid", 108, Some(177), Allow, "reads facts about the machine or the caller"),
    call("setpgid", 109, Some(154), Allow, "only processes of the caller's own session"),
    call("getppid", 110, Some(173), Allow, "reads facts about the machine or the caller"),
    call("getpgrp", 111, None, Allow, "reads facts about the machine or the caller"),
    call("setsid", 112, Some(157), Allow, "only processes of the caller's own session"),
    call("setreuid", 113, Some(145), Allow, "only between ids the caller already has: it has no capability"),
    call("setregid", 114, Some(143), Allow, "only between ids the caller already has: it has no capability"),
    call("getgroups", 115, Some(158), Allow, "reads facts about the machine or the caller"),
    call("setgroups", 116, Some(159), NotPermitted, "changes rights"),
    call("setresuid", 117, Some(147), Allow, "only between ids the caller already has: it has no capability"),
    call("getresuid", 118, Some(148), Allow, "reads facts about the machine or the caller"),
    call("setresgid", 119, Some(149), Allow, "only between ids the caller already has: it has no capability"),
    call("getresgid", 120, Some(150), Allow, "reads facts about the machine or the caller"),
    call("getpgid", 121, Some(155), Allow, "reads facts about the machine or the caller"),
    call("setfsuid", 122, Some(151), Allow, "only between ids the caller already has: it has no capability"),
    call("setfsgid", 123, Some(152), Allow, "only between ids the caller already has: it has no capability"),
    call("getsid", 124, Some(156), Allow, "reads facts about the machine or the caller"),
    call("capget", 125, Some(90), Allow, "reads facts about the machine or the caller"),
    call("capset", 126, Some(91), NotPermitted, "changes rights"),
    call("rt_sigpending", 127, Some(136), Allow, "only the caller's own signals and handlers"),
    call("rt_sigtimedwait", 128, Some(137), Allow, "only the caller's own signals and handlers"),
    call("rt_sigqueueinfo", 129, Some(138), NotPermitted, "signals a process by its number"),
    call("rt_sigsuspend", 130, Some(133), Allow, "only the caller's own signals and handlers"),
    call("sigaltstack", 131, Some(132), Allow, "only the caller's own signals and handlers"),
    call("utime", 132, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("mknod", 133, None, If(Condition::NodeMode { mode: 1 }), "only files and pipes, without a set-user-id bit"),
    call("uselib", 134, None, NotPermitted, "old or unused"),
    call("personality", 135, Some(92), Allow, "a setting of the caller only"),
    call("ustat", 136, None, NotPermitted, "old or unused"),
    call("statfs", 137, Some(43), Allow, "shows only facts about a path, which the spec accepts"),
    call("fstatfs", 138, Some(44), Allow, "shows only facts about a path, which the spec accepts"),
    call("sysfs", 139, None, NotPermitted, "old or unused"),
    call("getpriority", 140, Some(141), Allow, "reads the scheduling of a process and changes nothing"),
    call("setpriority", 141, Some(140), If(Condition::OwnPriority), "with 0 for the user or the group it slows every process of the user"),
    call("sched_setparam", 142, Some(118), If(Condition::OwnProcess), "a process number reaches the hub"),
    call("sched_getparam", 143, Some(121), Allow, "reads the scheduling of a process and changes nothing"),
    call("sched_setscheduler", 144, Some(119), If(Condition::OwnProcess), "a process number reaches the hub"),
    call("sched_getscheduler", 145, Some(120), Allow, "reads the scheduling of a process and changes nothing"),
    call("sched_get_priority_max", 146, Some(125), Allow, "reads the scheduling of a process and changes nothing"),
    call("sched_get_priority_min", 147, Some(126), Allow, "reads the scheduling of a process and changes nothing"),
    call("sched_rr_get_interval", 148, Some(127), Allow, "reads the scheduling of a process and changes nothing"),
    call("mlock", 149, Some(228), Allow, "only the caller's own memory"),
    call("munlock", 150, Some(229), Allow, "only the caller's own memory"),
    call("mlockall", 151, Some(230), Allow, "only the caller's own memory"),
    call("munlockall", 152, Some(231), Allow, "only the caller's own memory"),
    call("vhangup", 153, Some(58), NotPermitted, "changes the whole system"),
    call("modify_ldt", 154, None, NotPermitted, "access to the hardware or old processor tables"),
    call("pivot_root", 155, Some(41), NotPermitted, "changes what the file system shows"),
    call("_sysctl", 156, None, NotPermitted, "old or unused"),
    call("prctl", 157, Some(167), If(Condition::PrctlOption), "only options that act on the caller"),
    call("arch_prctl", 158, None, Allow, "a setting of the caller only"),
    call("adjtimex", 159, Some(171), NotPermitted, "changes the whole system"),
    call("setrlimit", 160, Some(164), If(Condition::OwnLimits), "the marker and the crash limit stay"),
    call("chroot", 161, Some(51), NotPermitted, "changes what the file system shows"),
    call("sync", 162, Some(81), NotPermitted, "makes the disks of the whole machine work"),
    call("acct", 163, Some(89), NotPermitted, "changes the whole system"),
    call("settimeofday", 164, Some(170), NotPermitted, "changes the whole system"),
    call("mount", 165, Some(40), NotPermitted, "changes what the file system shows"),
    call("umount2", 166, Some(39), NotPermitted, "changes what the file system shows"),
    call("swapon", 167, Some(224), NotPermitted, "changes the whole system"),
    call("swapoff", 168, Some(225), NotPermitted, "changes the whole system"),
    call("reboot", 169, Some(142), NotPermitted, "changes the whole system"),
    call("sethostname", 170, Some(161), NotPermitted, "changes the whole system"),
    call("setdomainname", 171, Some(162), NotPermitted, "changes the whole system"),
    call("iopl", 172, None, NotPermitted, "access to the hardware or old processor tables"),
    call("ioperm", 173, None, NotPermitted, "access to the hardware or old processor tables"),
    call("create_module", 174, None, NotPermitted, "old or unused"),
    call("init_module", 175, Some(105), NotPermitted, "changes the whole system"),
    call("delete_module", 176, Some(106), NotPermitted, "changes the whole system"),
    call("get_kernel_syms", 177, None, NotPermitted, "old or unused"),
    call("query_module", 178, None, NotPermitted, "old or unused"),
    call("quotactl", 179, Some(60), NotPermitted, "changes the whole system"),
    call("nfsservctl", 180, Some(42), NotPermitted, "old or unused"),
    call("getpmsg", 181, None, NotPermitted, "old or unused"),
    call("putpmsg", 182, None, NotPermitted, "old or unused"),
    call("afs_syscall", 183, None, NotPermitted, "old or unused"),
    call("tuxcall", 184, None, NotPermitted, "old or unused"),
    call("security", 185, None, NotPermitted, "old or unused"),
    call("gettid", 186, Some(178), Allow, "reads facts about the machine or the caller"),
    call("readahead", 187, Some(213), Allow, "only a descriptor the caller holds"),
    call("setxattr", 188, Some(5), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("lsetxattr", 189, Some(6), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("fsetxattr", 190, Some(7), NotSupported, "changes attributes, also through a file that is open for reading; `cp -p` of coreutils 8.32 goes on only after this answer"),
    call("getxattr", 191, Some(8), Allow, "shows only facts about a path, which the spec accepts"),
    call("lgetxattr", 192, Some(9), Allow, "shows only facts about a path, which the spec accepts"),
    call("fgetxattr", 193, Some(10), Allow, "shows only facts about a path, which the spec accepts"),
    call("listxattr", 194, Some(11), Allow, "shows only facts about a path, which the spec accepts"),
    call("llistxattr", 195, Some(12), Allow, "shows only facts about a path, which the spec accepts"),
    call("flistxattr", 196, Some(13), Allow, "shows only facts about a path, which the spec accepts"),
    call("removexattr", 197, Some(14), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("lremovexattr", 198, Some(15), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("fremovexattr", 199, Some(16), NotPermitted, "changes attributes, also through a file that is open for reading"),
    call("tkill", 200, Some(130), NotPermitted, "signals a process by its number"),
    call("time", 201, None, Allow, "reads the clock"),
    call("futex", 202, Some(98), If(Condition::FutexOperation), "a priority-inheritance lock raises the priority of any process"),
    call("sched_setaffinity", 203, Some(122), If(Condition::OwnProcess), "a process number reaches the hub"),
    call("sched_getaffinity", 204, Some(123), Allow, "reads the scheduling of a process and changes nothing"),
    call("set_thread_area", 205, None, NotPermitted, "access to the hardware or old processor tables"),
    call("io_setup", 206, Some(0), NotPermitted, "one limit for the whole machine"),
    call("io_destroy", 207, Some(1), NotPermitted, "one limit for the whole machine"),
    call("io_getevents", 208, Some(4), NotPermitted, "one limit for the whole machine"),
    call("io_submit", 209, Some(2), NotPermitted, "one limit for the whole machine"),
    call("io_cancel", 210, Some(3), NotPermitted, "one limit for the whole machine"),
    call("get_thread_area", 211, None, NotPermitted, "access to the hardware or old processor tables"),
    call("lookup_dcookie", 212, Some(18), NotPermitted, "old or unused"),
    call("epoll_create", 213, None, Allow, "waits on descriptors the caller holds"),
    call("epoll_ctl_old", 214, None, NotPermitted, "old or unused"),
    call("epoll_wait_old", 215, None, NotPermitted, "old or unused"),
    call("remap_file_pages", 216, Some(234), NotPermitted, "old or unused"),
    call("getdents64", 217, Some(61), Allow, "lists an open folder; Landlock decides which can be opened"),
    call("set_tid_address", 218, Some(96), Allow, "a setting of the caller only"),
    call("restart_syscall", 219, Some(128), Allow, "only the caller's own signals and handlers"),
    call("semtimedop", 220, Some(192), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("fadvise64", 221, Some(223), Allow, "only a descriptor the caller holds"),
    call("timer_create", 222, Some(107), Allow, "only the caller's own timers"),
    call("timer_settime", 223, Some(110), Allow, "only the caller's own timers"),
    call("timer_gettime", 224, Some(108), Allow, "only the caller's own timers"),
    call("timer_getoverrun", 225, Some(109), Allow, "only the caller's own timers"),
    call("timer_delete", 226, Some(111), Allow, "only the caller's own timers"),
    call("clock_settime", 227, Some(112), NotPermitted, "changes the whole system"),
    call("clock_gettime", 228, Some(113), Allow, "reads the clock"),
    call("clock_getres", 229, Some(114), Allow, "reads the clock"),
    call("clock_nanosleep", 230, Some(115), Allow, "only the caller's own timers"),
    call("exit_group", 231, Some(94), Allow, "ends the caller or collects its own children"),
    call("epoll_wait", 232, None, Allow, "waits on descriptors the caller holds"),
    call("epoll_ctl", 233, Some(21), Allow, "waits on descriptors the caller holds"),
    call("tgkill", 234, Some(131), NotPermitted, "signals a process by its number"),
    call("utimes", 235, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("vserver", 236, None, NotPermitted, "old or unused"),
    call("mbind", 237, Some(235), Allow, "only the caller's own memory"),
    call("set_mempolicy", 238, Some(237), Allow, "only the caller's own memory"),
    call("get_mempolicy", 239, Some(236), Allow, "only the caller's own memory"),
    call("mq_open", 240, Some(180), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("mq_unlink", 241, Some(181), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("mq_timedsend", 242, Some(182), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("mq_timedreceive", 243, Some(183), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("mq_notify", 244, Some(184), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("mq_getsetattr", 245, Some(185), NotPermitted, "shared memory, semaphores and queues reach other programs of the user"),
    call("kexec_load", 246, Some(104), NotPermitted, "changes the whole system"),
    call("waitid", 247, Some(95), Allow, "ends the caller or collects its own children"),
    call("add_key", 248, Some(217), NotPermitted, "reaches the keys of the user"),
    call("request_key", 249, Some(218), NotPermitted, "reaches the keys of the user"),
    call("keyctl", 250, Some(219), NotPermitted, "reaches the keys of the user"),
    call("ioprio_set", 251, Some(30), If(Condition::OwnDiskPriority), "with 0 for the user or the group it slows every process of the user"),
    call("ioprio_get", 252, Some(31), Allow, "reads the scheduling of a process and changes nothing"),
    call("inotify_init", 253, None, NotPermitted, "shows names in closed folders"),
    call("inotify_add_watch", 254, Some(27), NotPermitted, "shows names in closed folders"),
    call("inotify_rm_watch", 255, Some(28), NotPermitted, "shows names in closed folders"),
    call("migrate_pages", 256, Some(238), NotPermitted, "reads or changes another process"),
    call("openat", 257, Some(56), If(Condition::OpenFlags { flags: 2, mode: 3 }), "access mode 3 and O_TRUNC empty a file that Landlock 1 closes"),
    call("mkdirat", 258, Some(34), Allow, "Landlock decides, by the folder of the path"),
    call("mknodat", 259, Some(33), If(Condition::NodeMode { mode: 2 }), "only files and pipes, without a set-user-id bit"),
    call("fchownat", 260, Some(54), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("futimesat", 261, None, NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("newfstatat", 262, Some(79), Allow, "shows only facts about a path, which the spec accepts"),
    call("unlinkat", 263, Some(35), Allow, "Landlock decides, by the folder of the path"),
    call("renameat", 264, Some(38), Allow, "Landlock decides, by the folder of the path"),
    call("linkat", 265, Some(37), Allow, "Landlock decides, by the folder of the path"),
    call("symlinkat", 266, Some(36), Allow, "Landlock decides, by the folder of the path"),
    call("readlinkat", 267, Some(78), Allow, "shows only facts about a path, which the spec accepts"),
    call("fchmodat", 268, Some(53), NotPermitted, "changes a file by path, which Landlock 1 does not cover"),
    call("faccessat", 269, Some(48), Allow, "shows only facts about a path, which the spec accepts"),
    call("pselect6", 270, Some(72), Allow, "waits on descriptors the caller holds"),
    call("ppoll", 271, Some(73), Allow, "waits on descriptors the caller holds"),
    call("unshare", 272, Some(97), NotPermitted, "changes what the file system shows"),
    call("set_robust_list", 273, Some(99), Allow, "a setting of the caller only"),
    call("get_robust_list", 274, Some(100), NotPermitted, "reads or changes another process"),
    call("splice", 275, Some(76), Allow, "only a descriptor the caller holds"),
    call("tee", 276, Some(77), Allow, "only a descriptor the caller holds"),
    call("sync_file_range", 277, Some(84), Allow, "only a descriptor the caller holds"),
    call("vmsplice", 278, Some(75), Allow, "only a descriptor the caller holds"),
    call("move_pages", 279, Some(239), NotPermitted, "reads or changes another process"),
    call("utimensat", 280, Some(88), If(Condition::NoPath), "Landlock 1 does not cover the times of a path"),
    call("epoll_pwait", 281, Some(22), Allow, "waits on descriptors the caller holds"),
    call("signalfd", 282, None, Allow, "only the caller's own signals and handlers"),
    call("timerfd_create", 283, Some(85), Allow, "only the caller's own timers"),
    call("eventfd", 284, None, Allow, "a channel between processes of the action"),
    call("fallocate", 285, Some(47), Allow, "only a descriptor the caller holds"),
    call("timerfd_settime", 286, Some(86), Allow, "only the caller's own timers"),
    call("timerfd_gettime", 287, Some(87), Allow, "only the caller's own timers"),
    call("accept4", 288, Some(242), NotPermitted, "no socket to the outside"),
    call("signalfd4", 289, Some(74), Allow, "only the caller's own signals and handlers"),
    call("eventfd2", 290, Some(19), Allow, "a channel between processes of the action"),
    call("epoll_create1", 291, Some(20), Allow, "waits on descriptors the caller holds"),
    call("dup3", 292, Some(24), Allow, "only a descriptor the caller holds"),
    call("pipe2", 293, Some(59), Allow, "a channel between processes of the action"),
    call("inotify_init1", 294, Some(26), NotPermitted, "shows names in closed folders"),
    call("preadv", 295, Some(69), Allow, "only a descriptor the caller holds"),
    call("pwritev", 296, Some(70), Allow, "only a descriptor the caller holds"),
    call("rt_tgsigqueueinfo", 297, Some(240), NotPermitted, "signals a process by its number"),
    call("perf_event_open", 298, Some(241), NotPermitted, "reads or changes another process"),
    call("recvmmsg", 299, Some(243), NotPermitted, "no socket to the outside"),
    call("fanotify_init", 300, Some(262), NotPermitted, "shows names in closed folders"),
    call("fanotify_mark", 301, Some(263), NotPermitted, "shows names in closed folders"),
    call("prlimit64", 302, Some(261), If(Condition::OwnLimitsByProcess), "a process number reaches the hub; the marker and the crash limit stay"),
    call("name_to_handle_at", 303, Some(264), NotPermitted, "changes what the file system shows"),
    call("open_by_handle_at", 304, Some(265), NotPermitted, "changes what the file system shows"),
    call("clock_adjtime", 305, Some(266), NotPermitted, "changes the whole system"),
    call("syncfs", 306, Some(267), NotPermitted, "makes the disks of the whole machine work"),
    call("sendmmsg", 307, Some(269), NotPermitted, "no socket to the outside"),
    call("setns", 308, Some(268), NotPermitted, "changes what the file system shows"),
    call("getcpu", 309, Some(168), Allow, "reads facts about the machine or the caller"),
    call("process_vm_readv", 310, Some(270), NotPermitted, "reads or changes another process"),
    call("process_vm_writev", 311, Some(271), NotPermitted, "reads or changes another process"),
    call("kcmp", 312, Some(272), NotPermitted, "reads or changes another process"),
    call("finit_module", 313, Some(273), NotPermitted, "changes the whole system"),
    call("sched_setattr", 314, Some(274), If(Condition::OwnProcess), "a process number reaches the hub"),
    call("sched_getattr", 315, Some(275), Allow, "reads the scheduling of a process and changes nothing"),
    call("renameat2", 316, Some(276), Allow, "Landlock decides, by the folder of the path"),
    call("seccomp", 317, Some(277), Allow, "can only add rules to the caller"),
    call("getrandom", 318, Some(278), Allow, "random bytes"),
    call("memfd_create", 319, Some(279), Allow, "a file in memory that only the caller holds"),
    call("kexec_file_load", 320, Some(294), NotPermitted, "changes the whole system"),
    call("bpf", 321, Some(280), NotPermitted, "a powerful kernel interface that no tool here needs"),
    call("execveat", 322, Some(281), Allow, "runs a program in place of the caller; Landlock decides which, and no_new_privs holds"),
    call("userfaultfd", 323, Some(282), NotPermitted, "a powerful kernel interface that no tool here needs"),
    call("membarrier", 324, Some(283), Allow, "a setting of the caller only"),
    call("mlock2", 325, Some(284), Allow, "only the caller's own memory"),
    call("copy_file_range", 326, Some(285), Allow, "only a descriptor the caller holds"),
    call("preadv2", 327, Some(286), Allow, "only a descriptor the caller holds"),
    call("pwritev2", 328, Some(287), Allow, "only a descriptor the caller holds"),
    call("pkey_mprotect", 329, Some(288), Allow, "only the caller's own memory"),
    call("pkey_alloc", 330, Some(289), Allow, "only the caller's own memory"),
    call("pkey_free", 331, Some(290), Allow, "only the caller's own memory"),
    call("statx", 332, Some(291), Allow, "shows only facts about a path, which the spec accepts"),
    call("io_pgetevents", 333, Some(292), NotPermitted, "one limit for the whole machine"),
    call("rseq", 334, Some(293), Allow, "a setting of the caller only"),
    call("uretprobe", 335, None, NotPermitted, "only for probes of the kernel"),
    call("uprobe", 336, None, NotPermitted, "only for probes of the kernel"),
    call("pidfd_send_signal", 424, Some(424), NotImplemented, "signals or reads a process by a handle; libc uses the older call"),
    call("io_uring_setup", 425, Some(425), NotImplemented, "does the work of other calls past this filter"),
    call("io_uring_enter", 426, Some(426), NotImplemented, "does the work of other calls past this filter"),
    call("io_uring_register", 427, Some(427), NotImplemented, "does the work of other calls past this filter"),
    call("open_tree", 428, Some(428), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("move_mount", 429, Some(429), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("fsopen", 430, Some(430), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("fsconfig", 431, Some(431), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("fsmount", 432, Some(432), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("fspick", 433, Some(433), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("pidfd_open", 434, Some(434), NotImplemented, "signals or reads a process by a handle; libc uses the older call"),
    call("clone3", 435, Some(435), NotImplemented, "its flags are in memory, where a filter cannot see them; libc uses the older call"),
    call("close_range", 436, Some(436), Allow, "only a descriptor the caller holds"),
    call("openat2", 437, Some(437), NotImplemented, "its flags are in memory, where a filter cannot see them; libc uses the older call"),
    call("pidfd_getfd", 438, Some(438), NotImplemented, "signals or reads a process by a handle; libc uses the older call"),
    call("faccessat2", 439, Some(439), Allow, "shows only facts about a path, which the spec accepts"),
    call("process_madvise", 440, Some(440), NotImplemented, "signals or reads a process by a handle; libc uses the older call"),
    call("epoll_pwait2", 441, Some(441), Allow, "waits on descriptors the caller holds"),
    call("mount_setattr", 442, Some(442), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("quotactl_fd", 443, Some(443), NotImplemented, "no tool here needs it"),
    call("landlock_create_ruleset", 444, Some(444), Allow, "can only add rules to the caller"),
    call("landlock_add_rule", 445, Some(445), Allow, "can only add rules to the caller"),
    call("landlock_restrict_self", 446, Some(446), Allow, "can only add rules to the caller"),
    call("memfd_secret", 447, Some(447), NotImplemented, "no tool here needs it"),
    call("process_mrelease", 448, Some(448), NotImplemented, "signals or reads a process by a handle; libc uses the older call"),
    call("futex_waitv", 449, Some(449), NotImplemented, "newer form of futex, whose operation the filter checks"),
    call("set_mempolicy_home_node", 450, Some(450), NotImplemented, "no tool here needs it"),
    call("cachestat", 451, Some(451), NotImplemented, "no tool here needs it"),
    call("fchmodat2", 452, Some(452), NotImplemented, "changes a file by path, which Landlock 1 does not cover"),
    call("map_shadow_stack", 453, Some(453), Allow, "only the caller's own memory"),
    call("futex_wake", 454, Some(454), NotImplemented, "newer form of futex, whose operation the filter checks"),
    call("futex_wait", 455, Some(455), NotImplemented, "newer form of futex, whose operation the filter checks"),
    call("futex_requeue", 456, Some(456), NotImplemented, "newer form of futex, whose operation the filter checks"),
    call("statmount", 457, Some(457), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("listmount", 458, Some(458), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("lsm_get_self_attr", 459, Some(459), NotImplemented, "reads or changes security modules"),
    call("lsm_set_self_attr", 460, Some(460), NotImplemented, "reads or changes security modules"),
    call("lsm_list_modules", 461, Some(461), NotImplemented, "reads or changes security modules"),
    call("mseal", 462, Some(462), NotImplemented, "no tool here needs it"),
    call("setxattrat", 463, Some(463), NotImplemented, "changes a file by path, which Landlock 1 does not cover"),
    call("getxattrat", 464, Some(464), NotImplemented, "newer form of an allowed call; libc uses the older one"),
    call("listxattrat", 465, Some(465), NotImplemented, "newer form of an allowed call; libc uses the older one"),
    call("removexattrat", 466, Some(466), NotImplemented, "changes a file by path, which Landlock 1 does not cover"),
    call("open_tree_attr", 467, Some(467), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("file_getattr", 468, Some(468), NotImplemented, "newer form of an allowed call; libc uses the older one"),
    call("file_setattr", 469, Some(469), NotImplemented, "changes a file by path, which Landlock 1 does not cover"),
    call("listns", 470, Some(470), NotImplemented, "changes what the file system shows; libc uses the older call"),
    call("rseq_slice_yield", 471, Some(471), NotImplemented, "no tool here needs it"),
    call("fchroot", 472, Some(472), NotImplemented, "changes what the file system shows; libc uses the older call"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    /// Name, x86_64 number and aarch64 number of each call in the tables of Linux 7.4.
    fn kernel() -> HashMap<&'static str, (u32, Option<u32>)> {
        include_str!("kernel_7_4.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                (f[0], (f[1].parse().unwrap(), f[2].parse().ok()))
            })
            .collect()
    }

    /// `[allowed, with a condition, not permitted, not supported, not implemented]`.
    fn counts<'a>(calls: impl Iterator<Item = &'a Call>) -> [usize; 5] {
        let mut n = [0; 5];
        for c in calls {
            n[match c.class {
                Allow => 0,
                If(_) => 1,
                NotPermitted => 2,
                NotSupported => 3,
                NotImplemented => 4,
            }] += 1;
        }
        n
    }

    #[test]
    fn calls_have_one_class_each() {
        let mut names = HashSet::new();
        let (mut x86_64, mut aarch64) = (HashSet::new(), HashSet::new());
        for c in CALLS {
            assert!(names.insert(c.name), "{} is there twice", c.name);
            assert!(x86_64.insert(c.x86_64), "{} is there twice", c.x86_64);
            assert!(c.aarch64.is_none_or(|n| aarch64.insert(n)), "{}", c.name);
            assert!(c.reason.len() > 5, "{} has no reason", c.name);
        }
    }

    #[test]
    fn calls_count_matches_the_spec() {
        assert_eq!(CALLS.len(), 386);
        assert_eq!(counts(CALLS.iter()), [196, 22, 125, 1, 42]);
        let aarch64: Vec<&Call> = CALLS.iter().filter(|c| c.aarch64.is_some()).collect();
        assert_eq!(aarch64.len(), 328);
        assert_eq!(counts(aarch64.into_iter()), [170, 19, 96, 1, 42]);
    }

    #[test]
    fn calls_cover_every_number_the_kernel_table_has() {
        let kernel = kernel();
        assert_eq!(CALLS.len(), kernel.len());
        for c in CALLS {
            assert_eq!(
                kernel.get(c.name),
                Some(&(c.x86_64, c.aarch64)),
                "{}",
                c.name
            );
        }
        assert_eq!(CALLS.iter().map(|c| c.x86_64).max(), Some(LAST));
        assert_eq!(CALLS.iter().filter_map(|c| c.aarch64).max(), Some(LAST));
    }

    #[test]
    fn prctl_options_exclude_core_scheduling_and_ptracer() {
        // PR_SCHED_CORE, PR_SET_PTRACER, PR_SET_MM, PR_CAP_AMBIENT, PR_SET_SPECULATION_CTRL.
        for refused in [62, 0x5961_6d61, 35, 47, 53] {
            assert!(
                PRCTL_OPTIONS.iter().all(|(_, n, _)| *n != refused),
                "{refused}"
            );
        }
        assert_eq!(PRCTL_OPTIONS.len(), 22);
    }

    #[test]
    fn argument_lists_exclude_owners_signals_leases_and_terminals() {
        // F_SETOWN, F_SETSIG, F_SETOWN_EX, F_SETLEASE, F_NOTIFY.
        for refused in [8, 10, 15, 1024, 1026] {
            assert!(
                FCNTL_COMMANDS.iter().all(|(_, n, _)| *n != refused),
                "{refused}"
            );
        }
        // TIOCSTI, TIOCSCTTY, FIOSETOWN, SIOCSPGRP, FIOASYNC, FS_IOC_SETFLAGS, TIOCLINUX.
        for refused in [0x5412, 0x540E, 0x8901, 0x8902, 0x5452, 0x4008_6602, 0x541C] {
            assert!(
                IOCTL_REQUESTS.iter().all(|(_, n, _)| *n != refused),
                "{refused:#x}"
            );
        }
        for list in [PRCTL_OPTIONS, FCNTL_COMMANDS, IOCTL_REQUESTS] {
            let values: HashSet<u32> = list.iter().map(|(_, n, _)| *n).collect();
            assert_eq!(values.len(), list.len());
        }
    }
}

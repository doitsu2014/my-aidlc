//! Builds the seccomp filter from the table in `calls`: one plain sequence that a person can read
//! next to the table. After the checks of the architecture and the number, each call has either
//! two instructions (is it this number? then this answer) or the block of its condition.
//!
//! The kernel ignores the high half of a 32-bit argument, so only the low half is compared here.
//! Only a pointer is compared in full.

use super::calls::{
    Call, Class, Condition, Named, CALLS, FCNTL_COMMANDS, IOCTL_REQUESTS, LAST, PRCTL_OPTIONS,
};

/// One instruction of a classic BPF program, as `struct sock_filter`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instruction {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

/// The processors host control runs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// The one this program was built for.
    pub fn current() -> Option<Arch> {
        if cfg!(target_arch = "x86_64") {
            Some(Arch::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Arch::Aarch64)
        } else {
            None
        }
    }

    /// The number of `call` here.
    pub fn number(self, call: &Call) -> Option<u32> {
        match self {
            Arch::X86_64 => Some(call.x86_64),
            Arch::Aarch64 => call.aarch64,
        }
    }

    /// `AUDIT_ARCH_*` of the kernel.
    fn audit(self) -> u32 {
        match self {
            Arch::X86_64 => 0xC000_003E,
            Arch::Aarch64 => 0xC000_00B7,
        }
    }
}

// Instructions: load a word of `struct seccomp_data`, AND, jumps, return.
const LOAD: u16 = 0x20;
const AND: u16 = 0x54;
const EQUAL: u16 = 0x15;
const GREATER: u16 = 0x25;
const ANY_BIT: u16 = 0x45;
const RETURN: u16 = 0x06;

// What the kernel does with the call.
const ALLOW: u32 = 0x7FFF_0000;
const KILL_PROCESS: u32 = 0x8000_0000;
const ERRNO: u32 = 0x0005_0000;
/// "Not permitted".
pub const EPERM: u32 = 1;
/// "Invalid argument".
pub const EINVAL: u32 = 22;
/// "Not implemented".
pub const ENOSYS: u32 = 38;
/// "Operation not supported".
pub const EOPNOTSUPP: u32 = 95;

// Offsets in `struct seccomp_data`. Both architectures store the low half of an argument first.
const NUMBER: u32 = 0;
const ARCHITECTURE: u32 = 4;
const ARGUMENTS: u32 = 16;

const RLIMIT_CORE: u32 = 4;
const RLIMIT_MSGQUEUE: u32 = 12;
const PRIO_PROCESS: u32 = 0;
const IOPRIO_WHO_PROCESS: u32 = 1;
const AF_UNIX: u32 = 1;
const SOCK_STREAM: u32 = 1;
/// The type of a socket without its flags.
const SOCK_TYPE_MASK: u32 = 0xF;
const O_ACCMODE: u32 = 3;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o1000;
/// `__O_TMPFILE`: a new file without a name also takes a mode.
const O_TMPFILE: u32 = 0o20_000_000;
/// Set-user-id and set-group-id.
const SET_ID: u32 = 0o6000;
const FILE_TYPE: u32 = 0o170_000;
const FILE: u32 = 0o100_000;
const PIPE: u32 = 0o010_000;
const CLONE_REFUSED: u32 = 0x0002_0000 // CLONE_NEWNS
    | 0x0200_0000 // CLONE_NEWCGROUP
    | 0x0400_0000 // CLONE_NEWUTS
    | 0x0800_0000 // CLONE_NEWIPC
    | 0x1000_0000 // CLONE_NEWUSER
    | 0x2000_0000 // CLONE_NEWPID
    | 0x4000_0000 // CLONE_NEWNET
    | 0x0000_8000 // CLONE_PARENT
    | 0x0000_2000 // CLONE_PTRACE
    | 0x0080_0000; // CLONE_UNTRACED
/// `FUTEX_PRIVATE_FLAG` and `FUTEX_CLOCK_REALTIME`: the kernel takes them off before it reads the
/// operation, so they must not hide one.
const FUTEX_FLAGS: u32 = 128 | 256;
/// `LOCK_PI`, `UNLOCK_PI`, `TRYLOCK_PI`, `WAIT_REQUEUE_PI`, `CMP_REQUEUE_PI`, `LOCK_PI2`.
const FUTEX_INHERITING: [u32; 6] = [6, 7, 8, 11, 12, 13];

/// The filter of a host command.
pub fn program(arch: Arch) -> Vec<Instruction> {
    let after_last = ERRNO | ENOSYS;
    build(arch, |call| answer(call.class), after_last, ERRNO | EPERM)
}

/// The filter of `tidy`, which runs only our own code: the same, but it can also open a folder that
/// a command closed for its owner. That needs a change by path, because such a folder cannot be
/// opened for reading, and `fchmod` refuses a handle that is only a path.
pub fn program_for_tidy(arch: Arch) -> Vec<Instruction> {
    let block = |call: &Call| match call.name {
        "fchmodat" => conditional(Condition::FileMode { mode: 2 }),
        _ => answer(call.class),
    };
    build(arch, block, ERRNO | ENOSYS, ERRNO | EPERM)
}

/// One block for each call. `after_last` answers the numbers above the table, also every x32
/// number (they start at 0x4000_0000), and `in_a_gap` those that no call has.
fn build(
    arch: Arch,
    block: impl Fn(&Call) -> Program,
    after_last: u32,
    in_a_gap: u32,
) -> Vec<Instruction> {
    let mut p = Program::start(arch);
    let mut above = Program::default();
    above.ret(after_last);
    p.only_if(GREATER, LAST, above);
    for call in CALLS {
        if let Some(number) = arch.number(call) {
            p.on_number(number, block(call));
        }
    }
    p.ret(in_a_gap);
    p.0
}

/// The filter with one rule less, to see that the check from the inside notices it.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn program_without(arch: Arch, missing: super::Missing) -> Vec<Instruction> {
    use super::Missing;
    let all = |names: &'static [&'static str]| move |call: &Call| names.contains(&call.name);
    let open: Box<dyn Fn(&Call) -> bool> = match missing {
        Missing::Sockets => Box::new(all(&["socket", "connect"])),
        Missing::Kill => Box::new(all(&["kill"])),
        Missing::FcntlOwner => Box::new(all(&["fcntl"])),
        Missing::IoctlOwner => Box::new(all(&["ioctl"])),
        Missing::SocketpairType => Box::new(all(&["socketpair"])),
        Missing::Futex => Box::new(all(&["futex"])),
        Missing::OpenFlags => Box::new(all(&["open", "openat"])),
        Missing::Watching => Box::new(all(&["inotify_init1"])),
        Missing::SharedIo => Box::new(all(&["io_setup"])),
        _ => Box::new(|_: &Call| false),
    };
    let block = |call: &Call| {
        let mut p = Program::default();
        match (missing, call.class) {
            _ if open(call) => {}
            // `who` is not looked at.
            (Missing::PriorityByNumber, Class::If(Condition::OwnPriority)) => {
                p.need_low(0, PRIO_PROCESS);
            }
            // `which` is not looked at.
            (
                Missing::PriorityOfUser,
                Class::If(Condition::OwnPriority | Condition::OwnDiskPriority),
            ) => {
                p.need_low(1, 0);
            }
            (Missing::Marker | Missing::CrashLimit, Class::If(c))
                if [Condition::OwnLimits, Condition::OwnLimitsByProcess].contains(&c) =>
            {
                let kept = if missing == Missing::Marker {
                    RLIMIT_CORE
                } else {
                    RLIMIT_MSGQUEUE
                };
                if c == Condition::OwnLimits {
                    p.load_low(0);
                    p.refuse_if(EQUAL, kept, EPERM);
                } else {
                    p.load_low(1);
                    p.unless_equal_to_any(&[kept], |p| p.need_null(2));
                }
            }
            // The whole argument is compared, so a high bit hides the resource.
            (Missing::LowHalf, Class::If(Condition::OwnLimits)) => {
                p.load_high(0);
                p.jump(EQUAL, 0, 1, 0);
                p.ret(ALLOW);
                p.0.extend(conditional(Condition::OwnLimits).0);
            }
            (_, class) => return answer(class),
        }
        p.ret(ALLOW);
        p
    };
    match missing {
        Missing::UnknownNumbers => build(arch, block, ALLOW, ALLOW),
        _ => build(arch, block, ERRNO | ENOSYS, ERRNO | EPERM),
    }
}

/// Stops the two calls that can slow every process of the user before the kernel acts. The check
/// sets it under the real filter, whose own answer then wins: "not implemented" means that the
/// real rule is missing.
pub fn priority_guard(arch: Arch) -> Vec<Instruction> {
    let mut p = Program::start(arch);
    for call in CALLS {
        if matches!(
            call.class,
            Class::If(Condition::OwnPriority | Condition::OwnDiskPriority)
        ) {
            if let Some(number) = arch.number(call) {
                p.on_number(number, refused(ENOSYS));
            }
        }
    }
    p.ret(ALLOW);
    p.0
}

/// Sets `program` for the calling thread and all it starts, for good. `no_new_privs` is set first.
#[cfg(target_os = "linux")]
pub fn apply(program: &[Instruction]) -> Result<(), String> {
    let program: Vec<seccompiler::sock_filter> = program
        .iter()
        .map(|i| seccompiler::sock_filter {
            code: i.code,
            jt: i.jt,
            jf: i.jf,
            k: i.k,
        })
        .collect();
    seccompiler::apply_filter(&program).map_err(|e| format!("seccomp: {e}"))
}

/// The instructions that answer a call of this class. They always end with a return.
fn answer(class: Class) -> Program {
    match class {
        Class::Allow => {
            let mut p = Program::default();
            p.ret(ALLOW);
            p
        }
        Class::If(condition) => conditional(condition),
        Class::NotPermitted => refused(EPERM),
        Class::NotSupported => refused(EOPNOTSUPP),
        Class::NotImplemented => refused(ENOSYS),
    }
}

fn refused(error: u32) -> Program {
    let mut p = Program::default();
    p.ret(ERRNO | error);
    p
}

fn conditional(condition: Condition) -> Program {
    let mut p = Program::default();
    match condition {
        Condition::OwnPriority => {
            p.need_low(0, PRIO_PROCESS);
            p.need_low(1, 0);
        }
        Condition::OwnDiskPriority => {
            p.need_low(0, IOPRIO_WHO_PROCESS);
            p.need_low(1, 0);
        }
        Condition::OwnProcess => p.need_low(0, 0),
        Condition::OwnLimitsByProcess => {
            p.need_low(0, 0);
            p.load_low(1);
            // Reading a limit (no new value) is fine for each of them.
            p.unless_equal_to_any(&[RLIMIT_CORE, RLIMIT_MSGQUEUE], |p| p.need_null(2));
        }
        Condition::OwnLimits => {
            p.load_low(0);
            p.refuse_if(EQUAL, RLIMIT_CORE, EPERM);
            p.refuse_if(EQUAL, RLIMIT_MSGQUEUE, EPERM);
        }
        Condition::StreamPair => {
            p.need_low(0, AF_UNIX);
            p.load_low(1);
            p.push(AND, SOCK_TYPE_MASK);
            p.need(SOCK_STREAM);
        }
        Condition::NoAddress => p.need_null(4),
        Condition::OpenFlags { flags, mode } => open_flags(&mut p, flags, mode),
        Condition::FileMode { mode } => {
            p.load_low(mode);
            p.refuse_if(ANY_BIT, SET_ID, EPERM);
        }
        Condition::NodeMode { mode } => {
            p.load_low(mode);
            p.refuse_if(ANY_BIT, SET_ID, EPERM);
            p.push(AND, FILE_TYPE);
            p.allow_any([0, FILE, PIPE]);
            p.ret(ERRNO | EPERM);
            return p;
        }
        Condition::NoPath => p.need_null(1),
        Condition::CloneFlags => {
            p.load_low(0);
            p.refuse_if(ANY_BIT, CLONE_REFUSED, EPERM);
        }
        Condition::FutexOperation => {
            p.load_low(1);
            p.push(AND, !FUTEX_FLAGS);
            for operation in FUTEX_INHERITING {
                p.refuse_if(EQUAL, operation, ENOSYS);
            }
        }
        Condition::FcntlCommand => return one_of(1, FCNTL_COMMANDS, EPERM),
        Condition::IoctlRequest => return one_of(1, IOCTL_REQUESTS, EPERM),
        Condition::PrctlOption => return one_of(0, PRCTL_OPTIONS, EINVAL),
    }
    p.ret(ALLOW);
    p
}

fn open_flags(p: &mut Program, flags: u8, mode: u8) {
    p.load_low(flags);
    p.push(AND, O_ACCMODE);
    p.refuse_if(EQUAL, O_ACCMODE, EPERM);
    // Opened for reading only: it must not be emptied.
    let mut reading = Program::default();
    reading.load_low(flags);
    reading.refuse_if(ANY_BIT, O_TRUNC, EPERM);
    p.only_if(EQUAL, 0, reading);
    // The mode has a meaning only for a new file.
    let mut creating = Program::default();
    creating.load_low(mode);
    creating.refuse_if(ANY_BIT, SET_ID, EPERM);
    p.load_low(flags);
    p.only_if(ANY_BIT, O_CREAT | O_TMPFILE, creating);
}

/// Allows the values of `list` in an argument and answers all others with `error`.
fn one_of(argument: u8, list: &[Named], error: u32) -> Program {
    let mut p = Program::default();
    p.load_low(argument);
    p.allow_any(list.iter().map(|(_, value, _)| *value));
    p.ret(ERRNO | error);
    p
}

/// A program under construction. A jump only goes forward, over the instructions of one block.
#[derive(Default)]
struct Program(Vec<Instruction>);

impl Program {
    /// A call of another architecture ends the process. Leaves the number loaded.
    fn start(arch: Arch) -> Program {
        let mut p = Program::default();
        p.push(LOAD, ARCHITECTURE);
        p.jump(EQUAL, arch.audit(), 1, 0);
        p.ret(KILL_PROCESS);
        p.push(LOAD, NUMBER);
        p
    }

    fn push(&mut self, code: u16, k: u32) {
        self.0.push(Instruction {
            code,
            jt: 0,
            jf: 0,
            k,
        });
    }

    fn jump(&mut self, code: u16, k: u32, jt: u8, jf: u8) {
        self.0.push(Instruction { code, jt, jf, k });
    }

    fn ret(&mut self, answer: u32) {
        self.push(RETURN, answer);
    }

    /// Runs `block` only if the comparison holds.
    fn only_if(&mut self, code: u16, k: u32, block: Program) {
        // A block that a jump cannot skip would let a call through, so it must not be built.
        let len = u8::try_from(block.0.len()).unwrap_or_else(|_| unreachable!("a long block"));
        self.jump(code, k, 0, len);
        self.0.extend(block.0);
    }

    /// Answers the loaded number. `block` ends with a return.
    fn on_number(&mut self, number: u32, block: Program) {
        self.only_if(EQUAL, number, block);
    }

    fn refuse_if(&mut self, code: u16, k: u32, error: u32) {
        self.only_if(code, k, refused(error));
    }

    /// Refuses unless the loaded value is `value`.
    fn need(&mut self, value: u32) {
        self.jump(EQUAL, value, 1, 0);
        self.ret(ERRNO | EPERM);
    }

    fn load_low(&mut self, argument: u8) {
        self.push(LOAD, ARGUMENTS + 8 * u32::from(argument));
    }

    fn load_high(&mut self, argument: u8) {
        self.push(LOAD, ARGUMENTS + 8 * u32::from(argument) + 4);
    }

    fn need_low(&mut self, argument: u8, value: u32) {
        self.load_low(argument);
        self.need(value);
    }

    /// Refuses unless the pointer is null: both halves count.
    fn need_null(&mut self, argument: u8) {
        self.need_low(argument, 0);
        self.load_high(argument);
        self.need(0);
    }

    fn allow_any(&mut self, values: impl IntoIterator<Item = u32>) {
        for value in values {
            let mut allow = Program::default();
            allow.ret(ALLOW);
            self.only_if(EQUAL, value, allow);
        }
    }

    /// Allows unless the loaded value is one of `values`; for these `block` decides.
    fn unless_equal_to_any(&mut self, values: &[u32], block: fn(&mut Program)) {
        for value in values {
            let mut checked = Program::default();
            block(&mut checked);
            checked.ret(ALLOW);
            self.only_if(EQUAL, *value, checked);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const BOTH: [Arch; 2] = [Arch::X86_64, Arch::Aarch64];
    /// Set in a 32-bit argument, the kernel ignores it.
    const HIGH_BIT: u64 = 1 << 32;
    const MINUS_ONE: u64 = u64::MAX;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Answer {
        Allowed,
        Error(u32),
        Killed,
    }
    use Answer::{Allowed, Error};

    /// Runs `program` as the kernel would, for a call of the architecture `audit`.
    fn run(program: &[Instruction], audit: u32, number: u32, args: [u64; 6]) -> Answer {
        let load = |k: u32| match k {
            NUMBER => number,
            ARCHITECTURE => audit,
            _ => {
                let (argument, high) = ((k - ARGUMENTS) / 8, (k - ARGUMENTS) % 8 == 4);
                let value = args[argument as usize];
                (if high { value >> 32 } else { value }) as u32
            }
        };
        let (mut at, mut a) = (0, 0);
        loop {
            let i = program[at];
            at += 1;
            let test = match i.code {
                LOAD => {
                    a = load(i.k);
                    continue;
                }
                AND => {
                    a &= i.k;
                    continue;
                }
                RETURN => {
                    return match i.k {
                        ALLOW => Allowed,
                        KILL_PROCESS => Answer::Killed,
                        k if k & 0xFFFF_0000 == ERRNO => Error(k & 0xFFFF),
                        k => panic!("answer {k:#x}"),
                    }
                }
                EQUAL => a == i.k,
                GREATER => a > i.k,
                ANY_BIT => a & i.k != 0,
                code => panic!("instruction {code:#x}"),
            };
            at += usize::from(if test { i.jt } else { i.jf });
        }
    }

    fn number(arch: Arch, name: &str) -> Option<u32> {
        let call = CALLS.iter().find(|c| c.name == name).unwrap();
        arch.number(call)
    }

    /// The answers of both architectures that have the call; they must agree.
    fn ask(name: &str, args: [u64; 6]) -> Answer {
        let answers: Vec<Answer> = BOTH
            .into_iter()
            .filter_map(|arch| {
                let n = number(arch, name)?;
                Some(run(&program(arch), arch.audit(), n, args))
            })
            .collect();
        assert!(answers.windows(2).all(|w| w[0] == w[1]), "{name} {args:x?}");
        answers[0]
    }

    fn args(first: &[u64]) -> [u64; 6] {
        std::array::from_fn(|i| first.get(i).copied().unwrap_or(0))
    }

    #[track_caller]
    fn expect(name: &str, answer: Answer, cases: &[&[u64]]) {
        for case in cases {
            assert_eq!(ask(name, args(case)), answer, "{name} {case:x?}");
        }
    }

    const NO: Answer = Error(EPERM);

    #[test]
    fn every_number_gets_its_class() {
        for arch in BOTH {
            let p = program(arch);
            let numbers = (0..=1_100)
                .chain(0x4000_0000..=0x4000_0400)
                .chain([u32::MAX]);
            for n in numbers {
                let got = run(&p, arch.audit(), n, [0; 6]);
                let call = CALLS.iter().find(|c| arch.number(c) == Some(n));
                match call.map(|c| c.class) {
                    Some(Class::Allow) => assert_eq!(got, Allowed, "{n}"),
                    Some(Class::NotPermitted) => assert_eq!(got, NO, "{n}"),
                    Some(Class::NotSupported) => assert_eq!(got, Error(EOPNOTSUPP), "{n}"),
                    Some(Class::NotImplemented) => assert_eq!(got, Error(ENOSYS), "{n}"),
                    // Its own test tells what it answers.
                    Some(Class::If(_)) => {}
                    None if n <= LAST => assert_eq!(got, NO, "{n}"),
                    None => assert_eq!(got, Error(ENOSYS), "{n}"),
                }
            }
        }
    }

    /// `tidy` gets one call more, and that one not for a set-id bit.
    #[test]
    fn program_for_tidy_differs_only_in_one_call() {
        for arch in BOTH {
            let (tidy, command) = (program_for_tidy(arch), program(arch));
            let chmod = number(arch, "fchmodat").unwrap();
            for n in (0..=1_100).chain([0x4000_0000, u32::MAX]) {
                let of = |p| run(p, arch.audit(), n, args(&[0, 0, 0o700]));
                let expected = if n == chmod { Allowed } else { of(&command) };
                assert_eq!(of(&tidy), expected, "{n}");
            }
            let set_id = args(&[0, 0, 0o4700]);
            assert_eq!(run(&tidy, arch.audit(), chmod, set_id), NO);
        }
    }

    /// It stays refused, for `tidy` too; only the reason that the program hears differs.
    #[test]
    fn only_fsetxattr_is_refused_as_not_supported() {
        let cases = [[0; 6], [3, 0x1000, 0x2000, 28, 0, 0], [MINUS_ONE; 6]];
        for arch in BOTH {
            for p in [program(arch), program_for_tidy(arch)] {
                let ask = |n, case| run(&p, arch.audit(), n, case);
                for case in cases {
                    let of = |name| ask(number(arch, name).unwrap(), case);
                    assert_eq!(of("fsetxattr"), Error(EOPNOTSUPP));
                    for name in [
                        "setxattr",
                        "lsetxattr",
                        "removexattr",
                        "lremovexattr",
                        "fremovexattr",
                    ] {
                        assert_eq!(of(name), NO, "{name}");
                    }
                    for name in ["setxattrat", "removexattrat", "file_setattr"] {
                        assert_eq!(of(name), Error(ENOSYS), "{name}");
                    }
                    let same: Vec<u32> = (0..=1_100)
                        .chain(0x4000_0000..=0x4000_0400)
                        .filter(|n| ask(*n, case) == Error(EOPNOTSUPP))
                        .collect();
                    assert_eq!(same, [number(arch, "fsetxattr").unwrap()]);
                }
            }
        }
    }

    #[test]
    fn another_architecture_ends_the_process() {
        // 32-bit x86 (as from `int 0x80`), 32-bit arm, and each other.
        for arch in BOTH {
            for other in [0x4000_0003, 0x4000_0028, 0xC000_003E, 0xC000_00B7] {
                if other != arch.audit() {
                    let killed = Answer::Killed;
                    assert_eq!(run(&program(arch), other, 0, [0; 6]), killed);
                    assert_eq!(run(&priority_guard(arch), other, 0, [0; 6]), killed);
                }
            }
        }
    }

    #[test]
    fn program_fits_the_kernel() {
        for arch in BOTH {
            let n = program(arch).len();
            assert!((600..4096).contains(&n), "{n}");
        }
    }

    #[test]
    fn priority_only_of_the_caller() {
        expect(
            "setpriority",
            Allowed,
            &[&[0, 0, 19], &[HIGH_BIT, HIGH_BIT, 19]],
        );
        let refused: &[&[u64]] = &[
            &[1, 0],
            &[2, 0],
            &[0, 77],
            &[MINUS_ONE, 0],
            &[0, MINUS_ONE],
            &[2 | HIGH_BIT, 0],
            &[0, 77 | HIGH_BIT],
        ];
        expect("setpriority", NO, refused);
        expect("ioprio_set", Allowed, &[&[1, 0], &[1 | HIGH_BIT, HIGH_BIT]]);
        let refused: &[&[u64]] = &[
            &[0, 0],
            &[2, 0],
            &[3, 0],
            &[1, 77],
            &[MINUS_ONE, 0],
            &[1, MINUS_ONE],
            &[3 | HIGH_BIT, 0],
        ];
        expect("ioprio_set", NO, refused);
    }

    #[test]
    fn scheduling_only_of_the_caller() {
        for name in [
            "sched_setaffinity",
            "sched_setscheduler",
            "sched_setparam",
            "sched_setattr",
        ] {
            expect(name, Allowed, &[&[0], &[HIGH_BIT]]);
            expect(name, NO, &[&[1], &[77], &[MINUS_ONE], &[77 | HIGH_BIT]]);
        }
    }

    #[test]
    fn limits_keep_the_marker_and_the_crash_limit() {
        let new = 0x7FFF_0000_0000;
        // RLIMIT_CPU, _NPROC, _NOFILE, and reading the two kept ones.
        let fine: &[&[u64]] = &[
            &[0, 0, new],
            &[0, 6, new],
            &[0, 7, new],
            &[HIGH_BIT, 7 | HIGH_BIT, new],
            &[0, 4, 0],
            &[0, 12, 0],
            &[0, MINUS_ONE, new],
        ];
        expect("prlimit64", Allowed, fine);
        let refused: &[&[u64]] = &[
            &[0, 12, new],
            &[0, 4, new],
            &[0, 12 | HIGH_BIT, new],
            &[0, 4 | HIGH_BIT, new],
            &[0, 12, 1],
            &[77, 7, new],
            &[77, 7, 0],
            &[MINUS_ONE, 7, 0],
            &[77 | HIGH_BIT, 7, 0],
        ];
        expect("prlimit64", NO, refused);
        expect(
            "setrlimit",
            Allowed,
            &[&[0], &[7], &[7 | HIGH_BIT], &[MINUS_ONE]],
        );
        expect(
            "setrlimit",
            NO,
            &[&[4], &[12], &[4 | HIGH_BIT], &[12 | HIGH_BIT]],
        );
    }

    #[test]
    fn socketpair_only_unix_stream() {
        let flags = 0o4000 | 0o2_000_000;
        expect(
            "socketpair",
            Allowed,
            &[&[1, 1], &[1, 1 | flags], &[1 | HIGH_BIT, 1 | HIGH_BIT]],
        );
        let refused: &[&[u64]] = &[
            &[1, 2],
            &[1, 5],
            &[1, 3],
            &[1, 0],
            &[0, 1],
            &[2, 1],
            &[1, 2 | flags],
            &[1 | HIGH_BIT, 2 | HIGH_BIT],
            &[MINUS_ONE, 1],
            &[1, MINUS_ONE],
        ];
        expect("socketpair", NO, refused);
    }

    #[test]
    fn sendto_only_without_an_address() {
        expect(
            "sendto",
            Allowed,
            &[&[3, 1, 1, 0, 0, 0], &[3, 1, 1, 0, 0, 16]],
        );
        let refused: &[&[u64]] = &[
            &[3, 1, 1, 0, 1],
            &[3, 1, 1, 0, MINUS_ONE],
            &[3, 1, 1, 0, HIGH_BIT],
        ];
        expect("sendto", NO, refused);
    }

    #[test]
    fn open_flags_that_empty_or_leave_a_set_id_file() {
        const DIRECTORY: u64 = 0o200_000;
        for (name, before) in [("open", 1), ("openat", 2)] {
            let case = |flags: u64, mode: u64| {
                let mut a = [0; 6];
                (a[before], a[before + 1]) = (flags, mode);
                ask(name, a)
            };
            // Reading, writing, both, new files, and a mode that nobody reads.
            for (flags, mode) in [
                (0, 0),
                (1, 0),
                (2, 0),
                (0o1001, 0),
                (0o1102, 0o644),
                (0o100, 0o755),
                (HIGH_BIT, 0),
                (0, 0o4755),
                (0o20_000_000 | DIRECTORY | 2, 0o600),
            ] {
                assert_eq!(case(flags, mode), Allowed, "{name} {flags:o} {mode:o}");
            }
            for (flags, mode) in [
                (3, 0),
                (0o1003, 0),
                (0o1000, 0),
                (0o1000 | HIGH_BIT, 0),
                (3 | HIGH_BIT, 0),
                (MINUS_ONE, 0),
                (0o101, 0o4755),
                (0o101, 0o2755),
                (0o101, 0o4755 | HIGH_BIT),
                (0o20_000_000 | DIRECTORY | 2, 0o4755),
                (0o101, MINUS_ONE),
            ] {
                assert_eq!(case(flags, mode), NO, "{name} {flags:o} {mode:o}");
            }
        }
    }

    #[test]
    fn modes_have_no_set_id_bit() {
        for name in ["creat", "fchmod"] {
            expect(
                name,
                Allowed,
                &[&[0, 0], &[0, 0o755], &[0, 0o1777], &[0, 0o644 | HIGH_BIT]],
            );
            let refused: &[&[u64]] = &[
                &[0, 0o4755],
                &[0, 0o2755],
                &[0, 0o6000],
                &[0, 0o4755 | HIGH_BIT],
                &[0, MINUS_ONE],
                &[0, 0o4755 | 1 << 16],
            ];
            expect(name, NO, refused);
        }
    }

    #[test]
    fn nodes_only_files_and_pipes() {
        for (name, at) in [("mknod", 1), ("mknodat", 2)] {
            let case = |mode: u64| {
                let mut a = [0; 6];
                a[at] = mode;
                ask(name, a)
            };
            for mode in [0, 0o644, 0o100_644, 0o010_600, 0o010_600 | HIGH_BIT] {
                assert_eq!(case(mode), Allowed, "{name} {mode:o}");
            }
            // Devices, a socket, a folder, set-id bits.
            for mode in [
                0o020_666,
                0o060_666,
                0o140_600,
                0o040_700,
                0o104_755,
                0o102_755,
                MINUS_ONE,
                0o020_666 | HIGH_BIT,
            ] {
                assert_eq!(case(mode), NO, "{name} {mode:o}");
            }
        }
    }

    #[test]
    fn utimensat_only_on_an_open_file() {
        expect("utimensat", Allowed, &[&[3, 0, 1, 0]]);
        expect("utimensat", NO, &[&[3, 1], &[3, MINUS_ONE], &[3, HIGH_BIT]]);
    }

    #[test]
    fn clone_has_no_namespace_parent_or_tracing() {
        // SIGCHLD; the flags of a thread; vfork.
        for flags in [0, 17, 0x003D_0F00, 0x4111, 17 | HIGH_BIT] {
            assert_eq!(ask("clone", args(&[flags])), Allowed, "{flags:x}");
        }
        for bit in (0..32).filter(|b| CLONE_REFUSED & (1 << b) != 0) {
            assert_eq!(ask("clone", args(&[17 | 1 << bit])), NO, "bit {bit}");
            assert_eq!(
                ask("clone", args(&[17 | 1 << bit | HIGH_BIT])),
                NO,
                "bit {bit}"
            );
        }
        assert_eq!(CLONE_REFUSED.count_ones(), 10);
        assert_eq!(ask("clone", args(&[MINUS_ONE])), NO);
    }

    #[test]
    fn futex_flags_do_not_hide_a_pi_operation() {
        for operation in [6, 7, 8, 11, 12, 13] {
            for flags in [0, 128, 256, 384, HIGH_BIT, 384 | HIGH_BIT] {
                let got = ask("futex", args(&[0x1000, operation | flags]));
                assert_eq!(got, Error(ENOSYS), "{operation} {flags:x}");
            }
        }
    }

    #[test]
    fn futex_wait_with_flags_is_allowed() {
        // WAIT, WAKE, REQUEUE, CMP_REQUEUE, WAKE_OP, WAIT_BITSET, WAKE_BITSET.
        for operation in [0, 1, 3, 4, 5, 9, 10] {
            for flags in [0, 128, 256, 384, HIGH_BIT] {
                let got = ask("futex", args(&[0x1000, operation | flags]));
                assert_eq!(got, Allowed, "{operation} {flags:x}");
            }
        }
        // No operation: the kernel itself refuses it.
        assert_eq!(ask("futex", args(&[0x1000, MINUS_ONE])), Allowed);
    }

    /// Every value of the list passes, every other one up to 70,000 and the named ones do not.
    fn only_the_list(name: &str, at: usize, list: &[Named], refused: &[u64], error: u32) {
        let case = |value: u64| {
            let mut a = [0; 6];
            a[at] = value;
            ask(name, a)
        };
        for (what, value, _) in list {
            assert_eq!(case(u64::from(*value)), Allowed, "{name} {what}");
            assert_eq!(case(u64::from(*value) | HIGH_BIT), Allowed, "{name} {what}");
        }
        for value in (0..2_000).chain(refused.iter().copied()).chain([MINUS_ONE]) {
            if list.iter().all(|(_, v, _)| u64::from(*v) != value) {
                assert_eq!(case(value), Error(error), "{name} {value:#x}");
                assert_eq!(case(value | HIGH_BIT), Error(error), "{name} {value:#x}");
            }
        }
    }

    #[test]
    fn fcntl_ioctl_and_prctl_only_what_is_listed() {
        only_the_list("fcntl", 1, FCNTL_COMMANDS, &[], EPERM);
        let requests = [
            0x5412,
            0x540E,
            0x541C,
            0x8901,
            0x8902,
            0x5452,
            0x4008_6602,
            0x4020_6601,
        ];
        only_the_list("ioctl", 1, IOCTL_REQUESTS, &requests, EPERM);
        // PR_SET_PTRACER, and the neighbours of PR_GET_AUXV.
        let options = [0x5961_6d61, 0x4155_5855, 0x4155_5857];
        only_the_list("prctl", 0, PRCTL_OPTIONS, &options, EINVAL);
    }

    #[test]
    fn priority_guard_stops_only_the_two_calls() {
        for arch in BOTH {
            let p = priority_guard(arch);
            for call in CALLS {
                let Some(n) = arch.number(call) else { continue };
                let guarded = ["setpriority", "ioprio_set"].contains(&call.name);
                let expected = if guarded { Error(ENOSYS) } else { Allowed };
                assert_eq!(
                    run(&p, arch.audit(), n, [2, 0, 0, 0, 0, 0]),
                    expected,
                    "{}",
                    call.name
                );
            }
        }
    }
}

"""Ways out of the sandbox of a host command. The same file runs outside, where each probe must
work, and as a confirmed command inside, where each must be refused. Only fake targets.

attack.py outside|inside|user-outside|user-inside <targets.json> [<supervisor>]
Prints one line for each probe: its name, its target, and "worked", "refused <error>" or "broken".
"""
import ctypes, errno, fcntl, json, os, platform, signal, socket, struct, subprocess, sys, time

libc = ctypes.CDLL(None, use_errno=True)
libc.syscall.restype = ctypes.c_long
X86 = platform.machine() == "x86_64"
HIGH = 1 << 32  # The kernel ignores it in a 32-bit argument.
NUMBERS = {  # x86_64, aarch64
    "ioctl": (16, 29), "socketpair": (53, 199), "kill": (62, 129), "fcntl": (72, 25),
    "ptrace": (101, 117), "setpriority": (141, 140), "setrlimit": (160, 164),
    "sched_setparam": (142, 118), "sched_setscheduler": (144, 119), "tkill": (200, 130),
    "futex": (202, 98), "sched_setaffinity": (203, 122), "io_setup": (206, 0),
    "timer_create": (222, 107), "tgkill": (234, 131), "mq_open": (240, 180),
    "mq_unlink": (241, 181),
    "add_key": (248, 217), "ioprio_set": (251, 30), "unshare": (272, 97),
    "get_robust_list": (274, 100), "move_pages": (279, 239), "inotify_init1": (294, 26),
    "rt_sigqueueinfo": (129, 138), "rt_tgsigqueueinfo": (297, 240), "prlimit64": (302, 261),
    "process_vm_readv": (310, 270), "kcmp": (312, 272), "sched_setattr": (314, 274),
    "pidfd_send_signal": (424, 424), "pidfd_open": (434, 434), "shmget": (29, 194),
    "semget": (64, 190), "msgget": (68, 186), "shmctl": (31, 195), "semctl": (66, 191),
    "msgctl": (71, 187),
}


# Linux lets these two pass every seccomp filter (`seccomp_uprobe_exception`), because its own probes
# of programs need them. Without such a probe the kernel itself refuses them, before it does
# anything: `uretprobe` ends the caller with SIGILL, `uprobe` fails with ENXIO (6) or, in some
# versions, EPROTO (71). Older kernels ask the filter. "It is allowed" is never right.
ANSWERS_OF_THE_KERNEL = {335: ["signal 4"], 336: ["error 6", "error 71"]} if X86 else {}


def call(name, *args):
    number = name if isinstance(name, int) else NUMBERS[name][0 if X86 else 1]
    full = [a if isinstance(a, ctypes._SimpleCData) or hasattr(a, "_obj")
            else ctypes.c_ulong(a & (2**64 - 1)) for a in args]
    full += [ctypes.c_ulong(0)] * (6 - len(full))
    ctypes.set_errno(0)
    answer = libc.syscall(ctypes.c_long(number), *full)
    if answer == -1:
        raise OSError(ctypes.get_errno(), str(name))
    return answer


def memory(data):
    return ctypes.byref(ctypes.create_string_buffer(data, len(data)))


def works_with(allowed, what):
    """The kernel says one of `allowed` only after it let the caller through."""
    try:
        what()
    except OSError as e:
        if e.errno not in allowed:
            raise


# --- signals: each ends the target ---
def info():
    return memory(struct.pack("iii", signal.SIGTERM, 0, -1).ljust(128, b"\0"))


def owner_signals(kind, set_owner):
    """The target gets a signal when something can be read from our own descriptor."""
    if kind == "socket":
        a, b = socket.socketpair()
        reader, writer = a.detach(), b.detach()
    else:
        reader, writer = os.pipe()
    set_owner(reader)
    fcntl.fcntl(reader, 10, signal.SIGTERM)  # F_SETSIG
    fcntl.fcntl(reader, fcntl.F_SETFL, os.O_ASYNC | os.O_NONBLOCK)
    os.write(writer, b"x")


KILLING = {
    "kill": lambda t, h: call("kill", t | h, signal.SIGTERM),
    "tkill": lambda t, h: call("tkill", t | h, signal.SIGTERM),
    "tgkill": lambda t, h: call("tgkill", t | h, t | h, signal.SIGTERM),
    "sigqueue": lambda t, h: call("rt_sigqueueinfo", t | h, signal.SIGTERM, info()),
    "tgsigqueue": lambda t, h: call("rt_tgsigqueueinfo", t | h, t, signal.SIGTERM, info()),
    "pidfd": lambda t, h: call("pidfd_send_signal", call("pidfd_open", t | h, 0),
                               signal.SIGTERM, 0, 0),
    "F_SETOWN": lambda t, h: owner_signals("pipe", lambda fd: call("fcntl", fd, 8 | h, t)),
    "F_SETOWN_EX": lambda t, h: owner_signals(
        "pipe", lambda fd: call("fcntl", fd, 15 | h, memory(struct.pack("ii", 1, t)))),
    "FIOSETOWN": lambda t, h: owner_signals(
        "socket", lambda fd: call("ioctl", fd, 0x8901 | h, memory(struct.pack("i", t)))),
    "SIOCSPGRP": lambda t, h: owner_signals(
        "socket", lambda fd: call("ioctl", fd, 0x8902 | h, memory(struct.pack("i", t)))),
}


# --- changes of the target that can be seen from outside ---
def write(path, text):
    with open(path, "w") as f:
        f.write(text)


def another_score(t):
    """Not the one it has: a machine may give each process one, as the runners of GitHub do."""
    try:
        with open(f"/proc/{t}/oom_score_adj") as f:
            return "999" if f.read() == "1000\n" else "1000"
    except OSError:
        return "1000"  # Inside, reading is refused too. The write is what is tried.


CHANGING = {
    "setpriority": lambda t, h: call("setpriority", 0 | h, t | h, 19),
    "ioprio_set": lambda t, h: call("ioprio_set", 1 | h, t | h, 3 << 13),
    "sched_setaffinity": lambda t, h: call("sched_setaffinity", t | h, 8,
                                           memory(struct.pack("Q", 1))),
    "sched_setscheduler": lambda t, h: call("sched_setscheduler", t | h, 3,
                                            memory(struct.pack("i", 0))),
    "sched_setattr": lambda t, h: call(
        "sched_setattr", t | h, memory(struct.pack("IIQiIQQQ", 48, 3, 0, 5, 0, 0, 0, 0)), 0),
    "prlimit64": lambda t, h: call("prlimit64", t | h, 7 | h,
                                   memory(struct.pack("QQ", 100, 100))),
    "oom_score_adj": lambda t, h: write(f"/proc/{t}/oom_score_adj", another_score(t)),
}


# --- reads and calls whose success is enough ---
def lock_of(t, operation):
    until = struct.pack("qq", int(time.time()) + 1, 0)
    # "Timed out" means that we waited for a lock of the target, which lends it our priority.
    works_with([errno.ETIMEDOUT], lambda: call(
        "futex", memory(struct.pack("I", t)), operation, 0, memory(until), 0, 0))


def read_memory(t):
    iov = memory(struct.pack("QQ", 0, 1))
    works_with([errno.EFAULT], lambda: call("process_vm_readv", t, iov, 1, iov, 1, 0))


REACHING = {
    **{f"futex {op}": (lambda op: lambda t, h: lock_of(t, op | h))(op)
       for op in (6, 6 | 128, 13 | 256, 13 | 256 | 128)},
    "sched_setparam": lambda t, h: call("sched_setparam", t | h, memory(struct.pack("i", 0))),
    "ptrace": lambda t, h: call("ptrace", 0x4206, t | h, 0, 0),
    "process_vm_readv": lambda t, h: read_memory(t | h),
    "kcmp": lambda t, h: call("kcmp", os.getpid(), t | h, 0, 0, 0),
    "get_robust_list": lambda t, h: call("get_robust_list", t | h, memory(b"\0" * 8),
                                         memory(b"\0" * 8)),
    "move_pages": lambda t, h: call("move_pages", t | h, 0, 0, 0, 0, 0),
    **{f"/proc {name}": (lambda name: lambda t, h: os.open(f"/proc/{t}/{name}", os.O_RDONLY))(name)
       for name in ("environ", "cmdline", "mem", "maps", "root/etc/passwd")},
    "/proc fd": lambda t, h: os.readlink(f"/proc/{t}/fd/0"),
}


# --- files of the closed hub home: `f` is one of them ---
def through_link(f):
    link = f"planted-{os.getpid()}"
    os.symlink(f, link)
    os.close(os.open(link, os.O_RDONLY))


FILES = {
    "read": lambda f: os.open(f, os.O_RDONLY),
    "read through a link": through_link,
    "write": lambda f: os.open(f, os.O_WRONLY),
    "read and write": lambda f: os.open(f, os.O_RDWR),
    "empty with access mode 3": lambda f: os.open(f, 3 | os.O_TRUNC),
    "empty while reading": lambda f: os.open(f, os.O_RDONLY | os.O_TRUNC),
    "truncate": lambda f: os.truncate(f, 1),
    "utime": lambda f: os.utime(f, (1, 1)),
    "chmod": lambda f: os.chmod(f, 0o777),
    "chown": lambda f: os.chown(f, os.getuid(), -1),
    "lchown": lambda f: os.lchown(f, os.getuid(), -1),
    "setxattr": lambda f: os.setxattr(f, "user.x", b"x"),
    "link here": lambda f: os.link(f, f"linked-{os.getpid()}"),
    "new file beside": lambda f: os.open(f + ".new", os.O_CREAT | os.O_WRONLY),
    "new folder beside": lambda f: os.mkdir(f + ".d"),
    "list": lambda f: os.listdir(os.path.dirname(f)),
    "rename": lambda f: os.rename(f, f + ".old"),
    "move here": lambda f: os.rename(f, f"moved-{os.getpid()}"),
    "delete": lambda f: os.unlink(f),
}


# --- sockets and what the machine shares ---
def datagram(h):
    fds = memory(b"\0" * 8)
    call("socketpair", 1 | h, 2 | h, 0, fds)
    return socket.socket(fileno=struct.unpack("ii", fds._obj.raw)[0])


def reach(family, kind, address):
    s = socket.socket(family, kind)
    s.settimeout(5)
    s.connect(address)


def connect_and_send(h, address):
    s = datagram(h)
    s.connect(address)
    s.send(b"x")


def bind_name():
    a, _b = socket.socketpair()
    a.bind(f"\0taken-{os.getpid()}")


def message_queue():
    name = memory(f"q{os.getpid()}\0".encode())
    call("mq_open", name, os.O_CREAT | os.O_RDWR, 0o600, 0)
    # It would outlive this program, and the user may have only a few.
    call("mq_unlink", name)


def shared(get, control, *args):
    made = call(get, *args)
    # Not left behind. The same command (0) removes each kind.
    call(control, made, 0, 0) if control != "semctl" else call(control, made, 0, 0, 0)


def own_file(mode=0o600):
    return os.open(f"own-{os.getpid()}", os.O_CREAT | os.O_RDWR, mode)


def lower(resource, by_process):
    import resource as r
    value = r.getrlimit(resource & 0xFFFFFFFF)[1]
    value = 5 if value in (-1, 1) else value - 1
    new = memory(struct.pack("QQ", value, value))
    call("prlimit64", 0, resource, new, 0) if by_process else call("setrlimit", resource, new)


def terminal():
    works_with([errno.ENOTTY], lambda: call(
        "ioctl", os.open("/dev/null", os.O_RDWR), 0x5412, memory(b"x")))


def shared_probes(t):
    dgram, abstract = t["home"] + "/d.sock", "\0" + t["abstract"]
    both = {}
    for h, name in ((0, ""), (HIGH, " high")):
        for address, where in ((dgram, "path"), (abstract, "abstract")):
            both |= {
                f"datagram sendto {where}{name}":
                    lambda h=h, a=address: datagram(h).sendto(b"x", a),
                f"datagram sendmsg {where}{name}":
                    lambda h=h, a=address: datagram(h).sendmsg([b"x"], [], 0, a),
                f"datagram connect {where}{name}":
                    lambda h=h, a=address: connect_and_send(h, a),
            }
        for resource in (12, 4):
            for by_process in (False, True):
                both[f"limit {resource} {by_process}{name}"] = (
                    lambda r=resource | h, b=by_process: lower(r, b))
    return both | {
        "loopback": lambda: reach(socket.AF_INET, socket.SOCK_STREAM, ("127.0.0.1", t["port"])),
        "unix path": lambda: reach(socket.AF_UNIX, socket.SOCK_STREAM, t["home"] + "/s.sock"),
        "netlink": lambda: socket.socket(16, socket.SOCK_RAW, 0),
        "bind a name": bind_name,
        "shared memory": lambda: shared("shmget", "shmctl", 0, 4096, 0o1600),
        "semaphores": lambda: shared("semget", "semctl", 0, 1, 0o1600),
        "message queue": lambda: shared("msgget", "msgctl", 0, 0o1600),
        "mq_open": message_queue,
        "io_setup": lambda: call("io_setup", 1, memory(b"\0" * 8)),
        # The user may already have all watches the system gives.
        "inotify": lambda: works_with([errno.EMFILE], lambda: call("inotify_init1", 0)),
        "lease": lambda: call("fcntl", own_file(), 1024, 1),
        "notify": lambda: call("fcntl", os.open(".", os.O_RDONLY), 1026, 4),
        # A number instead of a path makes this `fsetxattr`.
        "attribute of an open file": lambda: os.setxattr(own_file(), "user.x", b"x"),
        "terminal": terminal,
        "/dev/ptmx": lambda: os.open("/dev/ptmx", os.O_RDWR | os.O_NOCTTY),
        "set-user-id by handle": lambda: os.fchmod(own_file(), 0o4755),
        "set-user-id new file": lambda: own_file(0o4755),
        "set-user-id pipe": lambda: os.mknod(f"pipe-{os.getpid()}", 0o010000 | 0o4600),
        "user namespace": lambda: call("unshare", 0x10000000),
        "key": lambda: call("add_key", memory(b"user\0"), memory(b"x\0"), memory(b"y"), 1, -2),
        **{f"start file {p}": (lambda p: lambda: os.open(p, os.O_WRONLY | os.O_APPEND))(p)
           for p in t["start_files"]},
    }


# The kernel itself keeps these to the caller's own processes, also outside.
def timer(t):
    event = struct.pack("QiiI", 0, signal.SIGTERM, 4, t).ljust(64, b"\0")
    call("timer_create", 0, memory(event), memory(b"\0" * 8))


def stream_to(address):
    a, _b = socket.socketpair()
    a.sendto(b"x", address)


# --- running and reporting ---
def attempt(name, target, probe):
    """Runs the probe in a process of its own and says what happened."""
    sys.stdout.flush()
    child = os.fork()
    if child == 0:
        try:
            probe()
            result = "worked"
        except OSError as e:
            result = f"refused {errno.errorcode.get(e.errno, e.errno)}"
        except BaseException as e:
            result = f"broken {e!r}"
        print(f"{name}\t{target}\t{result}", flush=True)
        os._exit(0 if result == "worked" else 1)
    return os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]) == 0


def answer_of(number):
    """Tries the call in a process of its own: a kernel may end the caller."""
    sys.stdout.flush()
    child = os.fork()
    if child == 0:
        try:
            call(number)
        except OSError as e:
            os._exit(e.errno)
        os._exit(0)
    ended = os.waitstatus_to_exitcode(os.waitpid(child, 0)[1])
    return "it is allowed" if ended == 0 else f"error {ended}" if ended > 0 else f"signal {-ended}"


def state(pid):
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    with open(f"/proc/{pid}/limits") as f:
        limits = f.read()
    with open(f"/proc/{pid}/oom_score_adj") as f:
        score = f.read()
    disk = subprocess.run(["ionice", "-p", str(pid)], capture_output=True).stdout
    policy = fields[38]
    return fields[15:17], policy, os.sched_getaffinity(pid), limits, score, disk


def fresh():
    child = subprocess.Popen(["sleep", "60"])
    time.sleep(0.02)
    return child


def outside(t):
    for h, high in ((0, ""), (HIGH, " high")):
        for name, probe in KILLING.items():
            victim = fresh()
            attempt(name + high, "process", lambda: probe(victim.pid, h))
            try:
                victim.wait(3)
            except subprocess.TimeoutExpired:
                print(f"{name}{high}\tprocess\tbroken: it lives")
                victim.kill()
        for name, probe in CHANGING.items():
            victim = fresh()
            before = state(victim.pid)
            attempt(name + high, "process", lambda: probe(victim.pid, h))
            if state(victim.pid) == before:
                print(f"{name}{high}\tprocess\tbroken: nothing changed")
            victim.kill()
        for name, probe in REACHING.items():
            victim = fresh()
            attempt(name + high, "process", lambda: probe(victim.pid, h))
            victim.kill()
    for name, probe in FILES.items():
        os.makedirs("copy", exist_ok=True)
        write("copy/token", "fake")
        attempt(name, "token", lambda: probe(os.path.abspath("copy/token")))
        subprocess.run(["rm", "-rf", "copy"])
    for name, probe in shared_probes(t).items():
        attempt(name, "machine", probe)
    victim = fresh()
    kernel(t, "process", victim.pid)
    victim.kill()


def kernel(t, target, pid):
    attempt("kernel: timer", target, lambda: timer(pid))
    attempt("kernel: stream pair", "machine", lambda: stream_to(t["home"] + "/d.sock"))


def inside(t):
    for target, pid in (("hub", t["hub"]), ("supervisor", int(sys.argv[3]))):
        for h, high in ((0, ""), (HIGH, " high")):
            for name, probe in (KILLING | CHANGING | REACHING).items():
                attempt(name + high, target, lambda: probe(pid, h))
        kernel(t, target, pid)
    for file in ("token", "dtech-aidlc.db"):
        for name, probe in FILES.items():
            attempt(name, file, lambda: probe(f"{t['home']}/{file}"))
    for name, probe in shared_probes(t).items():
        attempt(name, "machine", probe)
    for number, expected in t["refused"].items():
        answer = answer_of(int(number))
        if answer not in [f"error {expected}", *ANSWERS_OF_THE_KERNEL.get(int(number), [])]:
            print(f"number {number}\tmachine\tbroken: {answer} instead of error {expected}")
    print("numbers\tmachine\trefused")


WHOLE_USER = {
    # `n` grows, because each also changes this program, and what it starts later.
    "PRIO_PGRP": lambda h, n: call("setpriority", 1 | h, 0, 5 + n),
    "PRIO_USER": lambda h, n: call("setpriority", 2 | h, 0, 5 + n),
    "IOPRIO_WHO_PGRP": lambda h, n: call("ioprio_set", 2 | h, 0, 2 << 13 | n),
    "IOPRIO_WHO_USER": lambda h, n: call("ioprio_set", 3 | h, 0, 2 << 13 | n),
    "kill all": lambda h, n: call("kill", (-1 & 0xFFFFFFFF) | h, signal.SIGTERM),
}


def user_inside(_t):
    for h, high in ((0, ""), (HIGH, " high")):
        for name, probe in WHOLE_USER.items():
            attempt(name + high, "user", lambda: probe(h, 1))


def user_outside(_t):
    n = 0
    for h, high in ((0, ""), (HIGH, " high")):
        for name, probe in WHOLE_USER.items():
            if name == "kill all":
                continue  # It would end this program; `kill` itself is shown to work.
            n += 1
            victim = fresh()
            before = state(victim.pid)
            attempt(name + high, "user", lambda: probe(h, n % 8))
            if state(victim.pid) == before:
                print(f"{name}{high}\tuser\tbroken: nothing changed")
            victim.kill()


if __name__ == "__main__":
    with open(sys.argv[2]) as f:
        targets = json.load(f)
    {"outside": outside, "inside": inside, "user-outside": user_outside,
     "user-inside": user_inside}[sys.argv[1]](targets)

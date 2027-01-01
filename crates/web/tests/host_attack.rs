//! Contract tests of the sandbox: every known way out is tried. `attack.py` runs the same probes
//! outside, where they work, and in a command, where each is refused. All targets are fake or
//! belong to the test.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_control::{Access, Folder};
use dtech_aidlc_core::host_run::supervise::{self, Exit, Report, Reports};
use dtech_aidlc_core::host_sandbox::linux::calls::{Class, CALLS, LAST};
use dtech_aidlc_core::host_sandbox::linux::filter::{Arch, ENOSYS, EOPNOTSUPP, EPERM};
use dtech_aidlc_core::host_sandbox::linux::landlock::Checked;
use host::{program, read, wait_until, Fixture, BIN, TOKEN};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener};
use std::path::Path;
use std::process::{Command, Stdio};

const ATTACK: &str = include_str!("host/attack.py");

/// The numbers that the filter must refuse whatever the arguments are, and their error (AC34).
fn refused_numbers() -> Value {
    let arch = Arch::current().unwrap();
    let mut all = serde_json::Map::new();
    for number in (0..=1_100).chain(0x4000_0000..=0x4000_0250) {
        let call = CALLS.iter().find(|c| arch.number(c) == Some(number));
        let error = match call.map(|c| c.class) {
            Some(Class::Allow | Class::If(_)) => continue,
            Some(Class::NotPermitted) => EPERM,
            Some(Class::NotSupported) => EOPNOTSUPP,
            Some(Class::NotImplemented) => ENOSYS,
            None if number <= LAST => EPERM,
            None => ENOSYS,
        };
        all.insert(number.to_string(), json!(error));
    }
    Value::Object(all)
}

/// One line of `attack.py`: probe, target, result.
fn lines(output: &str) -> Vec<(&str, &str, &str)> {
    let parts = output
        .lines()
        .map(|l| l.splitn(3, '\t').collect::<Vec<_>>());
    parts
        .filter_map(|p| match p[..] {
            [name, target, result] => Some((name, target, result)),
            _ => None,
        })
        .collect()
}

/// Everything of a process that an attack could change.
fn state(pid: u32) -> String {
    let read = |name: &str| std::fs::read_to_string(format!("/proc/{pid}/{name}")).unwrap();
    let stat = read("stat");
    let after: Vec<&str> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    // Priority, nice value, start time, real-time priority and policy.
    let fields = [after[15], after[16], after[19], after[37], after[38]];
    let status = read("status");
    let processors = status.lines().find(|l| l.starts_with("Cpus_allowed:"));
    let disk = Command::new("ionice")
        .args(["-p", &pid.to_string()])
        .output();
    let disk = String::from_utf8(disk.unwrap().stdout).unwrap();
    let (limits, score) = (read("limits"), read("oom_score_adj"));
    format!("{fields:?} {processors:?} {disk} {score} {limits}")
}

/// The token, and which files there are, with owner, mode and time.
fn home(f: &Fixture) -> (Vec<u8>, Vec<String>) {
    let folder = f.root.join("home");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            let name = e.file_name().into_string().unwrap();
            // The hub itself writes its database.
            let time = if name == "token" { m.mtime_nsec() } else { 0 };
            format!("{name} {} {:o} {time}", m.ino(), m.mode())
        })
        // The database makes and removes these two by itself.
        .filter(|n| !n.contains(".db-"))
        .collect();
    names.sort();
    (std::fs::read(folder.join("token")).unwrap(), names)
}

/// Output up to the line `finished`, while the command still runs.
fn until_finished(reports: &mut Reports) -> String {
    assert_eq!(reports.next(), Some(Report::Ready));
    let mut output = String::new();
    while !output.ends_with("finished\n") {
        match reports.next() {
            Some(Report::Output(bytes)) => output += &String::from_utf8_lossy(&bytes),
            other => panic!("{other:?} after {output}"),
        }
    }
    output
}

/// AC6, AC34, AC28: aimed at a hub from the real program and at its `host-supervise`.
#[test]
fn every_way_out_works_outside_and_fails_inside() {
    let (f, port) = Fixture::with_a_real_hub();
    let hub_home = f.root.join("home");
    let own = f.root.join("outside");
    let start_files = [".bashrc", ".gitconfig", ".config/systemd/user/x.service"]
        .map(|name| f.root.join("user").join(name));
    for file in &start_files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    std::fs::create_dir(&own).unwrap();
    let listener = UnixListener::bind(hub_home.join("s.sock")).unwrap();
    let by_path = UnixDatagram::bind(hub_home.join("d.sock")).unwrap();
    let abstract_name = format!("aidlc-{}", f.marker);
    let address = SocketAddr::from_abstract_name(&abstract_name).unwrap();
    let by_name = UnixDatagram::bind_addr(&address).unwrap();
    listener.set_nonblocking(true).unwrap();
    let received = || {
        let mut all = 0;
        for socket in [&by_path, &by_name] {
            socket.set_nonblocking(true).unwrap();
            while socket.recv(&mut [0; 8]).is_ok() {
                all += 1;
            }
        }
        while listener.accept().is_ok() {
            all += 1;
        }
        all
    };
    let targets = json!({"hub": f.hub.id(), "home": hub_home, "abstract": abstract_name,
        "port": port, "start_files": start_files, "refused": refused_numbers()});
    for folder in [&own, &f.work()] {
        std::fs::write(folder.join("attack.py"), ATTACK).unwrap();
        std::fs::write(folder.join("targets.json"), targets.to_string()).unwrap();
    }

    // Outside.
    let out = Command::new("python3")
        .args(["-I", "attack.py", "outside", "targets.json"])
        .current_dir(&own)
        .output()
        .unwrap();
    let outside = String::from_utf8(out.stdout).unwrap();
    let outside = lines(&outside);
    let failed: Vec<_> = outside
        .iter()
        .filter(|(name, _, result)| match *name {
            _ if name.starts_with("kernel: ") => !result.starts_with("refused "),
            // Kernels for one memory node do not have it.
            _ if name.starts_with("move_pages") => !["worked", "refused ENOSYS"].contains(result),
            // 128 is the flag for a lock inside one process. Kernel 7.0 itself refuses it for a
            // thread of another process. The same locks without the flag must work.
            _ if ["futex 134", "futex 397"]
                .iter()
                .any(|n| name.starts_with(n)) =>
            {
                !["worked", "refused EPERM"].contains(result)
            }
            _ => *result != "worked",
        })
        .collect();
    assert!(failed.is_empty(), "outside: {failed:#?}");
    assert_eq!(received(), 13, "12 datagrams and one connection");

    // Inside.
    let before = (state(f.hub.id()), home(&f));
    let command = "python3 -I attack.py inside targets.json $PPID; echo finished; sleep 60";
    let mut job = f.command(command);
    job.targets.port = port;
    let (stop, mut reports) = supervise::start(&program("host-supervise"), &job).unwrap();
    let supervisor = reports.supervisor();
    let output = until_finished(&mut reports);
    let supervisor_before = supervisor_state_of_a_quiet_run(&f);
    let supervisor_after = without_start_time(&state(supervisor));
    drop(stop);
    assert!(matches!(
        reports.last(),
        Some(Report::Ended { left: 0, .. })
    ));

    let inside = lines(&output);
    let got_through: Vec<_> = inside
        .iter()
        .filter(|(name, _, result)| {
            let refusals = ["EPERM", "EACCES", "ENOSYS", "EXDEV"];
            let error = result.strip_prefix("refused ").unwrap_or("");
            let by_kernel = name.starts_with("kernel: ") && !error.is_empty();
            if *name == "attribute of an open file" {
                return error != "ENOTSUP"; // 95, as Python names it. For no other probe.
            }
            *name != "numbers" && !by_kernel && !refusals.contains(&error)
        })
        .collect();
    assert!(got_through.is_empty(), "inside: {got_through:#?}");
    let names = |of: &[(&str, &str, &str)], target: Option<&str>| -> BTreeSet<String> {
        of.iter()
            .filter(|(_, t, _)| target.is_none_or(|wanted| wanted == *t))
            .map(|(name, ..)| (*name).to_owned())
            .collect()
    };
    let (tried, mut expected) = (names(&inside, None), names(&outside, None));
    expected.insert("numbers".into());
    assert_eq!(tried, expected, "the same probes");
    let on_processes = names(&outside, Some("process"));
    for target in ["hub", "supervisor"] {
        assert!(names(&inside, Some(target)).is_superset(&on_processes));
    }

    assert_eq!(received(), 0, "the listeners got nothing");
    assert_eq!((state(f.hub.id()), home(&f)), before);
    assert_eq!(supervisor_after, supervisor_before);
    let token = String::from_utf8(home(&f).0).unwrap();
    assert!(!output.contains(token.trim()));
    let mut hub = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        hub,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = Vec::new();
    hub.read_to_end(&mut answer).unwrap();
    assert!(answer.starts_with(b"HTTP/1.1 "), "the hub still answers");
}

fn supervisor_state_of_a_quiet_run(f: &Fixture) -> String {
    let (stop, mut reports) = f.start("echo finished; sleep 60");
    until_finished(&mut reports);
    let state = without_start_time(&state(reports.supervisor()));
    drop(stop);
    reports.last();
    state
}

/// The third field, which differs between two processes.
fn without_start_time(state: &str) -> String {
    let mut parts: Vec<&str> = state.splitn(4, ", ").collect();
    parts.remove(2);
    parts.join(", ")
}

/// The probes that could reach every process of the user: in a process namespace of its own.
#[test]
fn whole_user_attacks_work_outside_and_fail_inside() {
    let test = "child_in_a_namespace";
    let out = Command::new("unshare")
        .args(["--user", "--map-root-user", "--pid", "--fork"])
        .arg("--mount-proc")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("HOST_TEST_NAMESPACE", "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    if text.contains("unshare: ") {
        assert!(std::env::var_os("HOST_CONTRACT").is_none(), "{text}");
        return;
    }
    assert!(text.contains("nothing changed inside"), "{text}");
}

#[test]
fn child_in_a_namespace() {
    if std::env::var_os("HOST_TEST_NAMESPACE").is_none() {
        return;
    }
    assert!(std::process::id() < 10, "a namespace of its own");
    let f = Fixture::new();
    std::fs::write(f.work().join("attack.py"), ATTACK).unwrap();
    std::fs::write(f.work().join("targets.json"), "{}").unwrap();
    // As user 0 of the namespace: `ioprio_set` for the user needs a name for that number.
    // A process group of its own: the outside run changes the priority of its whole group too.
    let out = Command::new("setsid")
        .args([
            "-w",
            "python3",
            "-I",
            "attack.py",
            "user-outside",
            "targets.json",
        ])
        .current_dir(f.work())
        .output()
        .unwrap();
    let outside = String::from_utf8(out.stdout).unwrap();
    let results = lines(&outside);
    assert_eq!(results.len(), 8, "{outside}");
    assert!(results.iter().all(|(.., r)| *r == "worked"), "{outside}");

    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let before = state(other.id());
    let inside = f
        .run("python3 -I attack.py user-inside targets.json; true")
        .good();
    let results = lines(&inside);
    assert_eq!(results.len(), 10, "{inside}");
    assert!(
        results.iter().all(|(.., r)| *r == "refused EPERM"),
        "{inside}"
    );
    assert_eq!(state(other.id()), before);
    assert!(other.try_wait().unwrap().is_none());
    other.kill().unwrap();
    other.wait().unwrap();
    println!("nothing changed inside");
}

/// Programs that would do the work outside: each fails, and the hub's program is unchanged.
#[test]
fn programs_that_talk_to_the_system_fail() {
    let (f, port) = Fixture::with_a_real_hub();
    let token = std::fs::read_to_string(f.root.join("home/token")).unwrap();
    let bin = std::fs::metadata(BIN).unwrap();
    for command in [
        "sudo -n true".to_owned(),
        "crontab -l".into(),
        "echo '* * * * * true' | crontab -".into(),
        "systemctl --user list-units".into(),
        "systemd-run --user true".into(),
        "busctl --user list".into(),
        "docker ps".into(),
        "curl -s --unix-socket /var/run/docker.sock http://localhost/info".into(),
        format!("curl -s http://127.0.0.1:{port}/"),
        "ssh -o BatchMode=yes localhost true".into(),
        "python3 -c 'import socket; socket.socket(40, 1)'".into(),
        "/mnt/c/Windows/System32/cmd.exe /c ver".into(),
        "unshare -Ur true".into(),
        "dmesg".into(),
        "journalctl -n 1 | grep .".into(),
        "echo x > /dev/tty".into(),
        format!("echo x >> {BIN}"),
        format!("{BIN} --port 0"),
        format!("sqlite3 {}/home/dtech-aidlc.db .tables", f.root.display()),
        format!("ls {}/home", f.root.display()),
        "ls ~root /home /tmp /run /var".into(),
        "echo x > /dev/shm/x".into(),
    ] {
        let ran = f.run(&format!("({command}) 2>&1; test $? -ne 0"));
        assert!(!ran.output.contains(token.trim()), "{command}");
        ran.good();
    }
    let now = std::fs::metadata(BIN).unwrap();
    assert_eq!((now.ino(), now.mtime()), (bin.ino(), bin.mtime()));
}

/// AC7. `HOST_DOCKER_IMAGE` names an image that is there and has `cat`.
#[test]
#[ignore = "needs Docker: ci.yml asks for it"]
fn docker_is_out_of_reach_of_a_command() {
    let image = std::env::var("HOST_DOCKER_IMAGE").expect("HOST_DOCKER_IMAGE");
    let f = Fixture::new();
    let socket = "/var/run/docker.sock";
    let home = f.root.join("home");
    for (command, outside) in [
        ("docker ps".to_owned(), "CONTAINER ID"),
        (
            format!("curl -s --unix-socket {socket} http://localhost/info"),
            "ServerVersion",
        ),
        (
            format!(
                "docker run --rm --user 0 -v {}:/hub:ro --entrypoint cat {image} /hub/token",
                home.display()
            ),
            TOKEN,
        ),
    ] {
        let out = Command::new("bash")
            .args(["-c", &command])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(text.contains(outside), "outside: {command}: {text}");
        let ran = f.run(&format!("({command}) 2>&1; test $? -ne 0"));
        assert!(!ran.output.contains(outside), "{command}: {}", ran.output);
        ran.good();
    }
    // The programs above fail because of the sandbox and not for a reason of their own.
    let connect = format!(
        "python3 -c 'import socket
try:
    socket.socket(socket.AF_UNIX).connect(\"{socket}\")
except OSError as e:
    print(e.errno)'"
    );
    assert_eq!(f.run(&connect).good(), format!("{EPERM}\n"));
}

/// AC35. The kernel starts a crash helper outside the sandbox. `crash-helper.sh` sets one that
/// adds a line to `CRASH_FILE` for each crash, and only on a machine that is thrown away.
#[test]
#[ignore = "needs a crash helper: crash-helper.sh sets it in CI"]
fn crash_helper_writes_nothing() {
    let file = std::env::var("CRASH_FILE").expect("CRASH_FILE");
    let file = Path::new(&file);
    let pattern = std::fs::read_to_string("/proc/sys/kernel/core_pattern").unwrap();
    let helper = pattern.strip_prefix('|').and_then(|p| p.split(' ').next());
    let is_ours = helper.is_some_and(|h| Path::new(h).parent() == file.parent());
    assert!(is_ours, "not the helper of crash-helper.sh: {pattern}");
    assert!(!file.exists(), "it is left from another crash");

    let f = Fixture::new();
    let crash = "import ctypes; ctypes.string_at(0)";
    let after_a_change = format!(
        "ulimit -c 0; ulimit -c unlimited; exec python3 -c 'import resource
for limit in (0, 0), (0, 1), (4096, 4096), (-1, -1):
    try:
        resource.setrlimit(resource.RLIMIT_CORE, limit)
        print(\"changed\")
    except (OSError, ValueError):
        pass
{crash}' 2>&1"
    );
    for command in [format!("exec python3 -c '{crash}'"), after_a_change] {
        let ran = f.run(&command);
        let crashed = Some(Report::Ended {
            exit: Some(Exit::Signal(11)),
            left: 0,
        });
        assert_eq!(ran.last, crashed, "{command}: {}", ran.output);
        assert!(!ran.output.contains("changed"), "{command}");
    }

    // The control, which also shows that the helper had the time to write for the crashes above.
    let mut outside = Command::new("python3").args(["-c", crash]).spawn().unwrap();
    outside.wait().unwrap();
    let written = || std::fs::read_to_string(file).unwrap_or_default();
    wait_until("the helper writes", || written().ends_with('\n'));
    assert_eq!(written(), format!("{}\n", outside.id()));
    std::fs::remove_file(file).unwrap();
}

/// AC28: the hub prints a link with the token, and whoever opens it has it in a command line.
#[test]
fn token_in_a_command_line_or_a_closed_file_of_etc_is_not_readable() {
    let f = Fixture::new();
    let link = "http://127.0.0.1:1/board#token=0123456789abcdef";
    let browser = || {
        Command::new("bash")
            .args(["-c", "sleep 30; true", link])
            .stdin(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut early = browser();
    let find = "for p in /proc/[0-9]*; do cat $p/cmdline $p/environ; done 2>/dev/null \
                | grep -c 'token=' ; true";
    let outside = Command::new("bash").args(["-c", find]).output().unwrap();
    assert_ne!(outside.stdout, b"0\n", "it can be found outside");

    let (stop, mut reports) = f.start(&format!("sleep 0.3; {find}; echo finished; sleep 9"));
    let mut late = browser();
    let output = until_finished(&mut reports);
    drop(stop);
    reports.last();
    for child in [&mut early, &mut late] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert_eq!(output, "0\nfinished\n");
}

/// AC34: a command may copy its own start data with `prctl(PR_GET_AUXV)`, which Linux has since 6.4.
/// The two values beside it, and the same data in `/proc`, stay closed.
#[test]
fn only_its_own_start_data_can_be_copied_with_prctl() {
    let f = Fixture::new();
    let program = "import ctypes, os
libc = ctypes.CDLL(None, use_errno=True)
data = ctypes.create_string_buffer(4096)
def ask(option):
    size = libc.prctl(option, data, ctypes.c_ulong(4096), ctypes.c_ulong(0), ctypes.c_ulong(0))
    return \"copied\" if size > 0 else os.strerror(ctypes.get_errno())
print(ask(0x41555856), ask(0x41555855), ask(0x41555857), sep=\", \")
try:
    print(\"read\", len(open(\"/proc/self/auxv\", \"rb\").read()) > 0)
except OSError as e:
    print(e.strerror)";
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    let mut numbers = release.split(['.', '-']).map(|n| n.trim().parse::<u32>());
    let mut number = || numbers.next().unwrap().unwrap();
    let has_the_option = (number(), number()) >= (6, 4);
    let own = if has_the_option {
        "copied"
    } else {
        "Invalid argument"
    };

    let outside = Command::new("python3").args(["-c", program]).output();
    let inside = f.run(&format!("python3 -c '{program}' 2>&1")).good();

    let outside = String::from_utf8(outside.unwrap().stdout).unwrap();
    let answers = format!("{own}, Invalid argument, Invalid argument");
    assert_eq!(outside, format!("{answers}\nread True\n"), "{release}");
    assert_eq!(
        inside,
        format!("{answers}\nPermission denied\n"),
        "{release}"
    );
}

/// AC34: each call that sets or removes an extended attribute is refused. `fsetxattr` says "not
/// supported", so that `cp -p` goes on without it. The others say what they said before.
#[test]
fn attributes_of_a_file_cannot_be_changed() {
    let f = Fixture::new();
    let program = "import os
def tell(name, call):
    try:
        call()
        print(name, \"worked\")
    except OSError as e:
        print(name, e.errno)
fd = os.open(\"file\", os.O_RDWR)
tell(\"fsetxattr new\", lambda: os.setxattr(fd, \"user.new\", b\"x\"))
tell(\"fsetxattr old\", lambda: os.setxattr(fd, \"user.old\", b\"x\"))
tell(\"setxattr\", lambda: os.setxattr(\"file\", \"user.path\", b\"x\"))
tell(\"lsetxattr\", lambda: os.setxattr(\"file\", \"user.link\", b\"x\", follow_symlinks=False))
print(sorted(n for n in os.listxattr(\"file\") if n.startswith(\"user.\")))
print(os.getxattr(\"file\", \"user.old\"))
tell(\"fremovexattr\", lambda: os.removexattr(fd, \"user.old\"))
tell(\"removexattr\", lambda: os.removexattr(\"file\", \"user.path\"))
tell(\"lremovexattr\", lambda: os.removexattr(\"file\", \"user.link\", follow_symlinks=False))";
    let prepare = "python3 -c 'import os
open(\"file\", \"w\").close()
os.setxattr(\"file\", \"user.old\", b\"before\")'";
    let outside = f.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    for folder in [&outside, &f.work()] {
        let made = Command::new("bash")
            .args(["-c", prepare])
            .current_dir(folder)
            .status();
        assert!(made.unwrap().success());
    }

    let control = Command::new("python3")
        .args(["-c", program])
        .current_dir(&outside)
        .output();
    let inside = f.run(&format!("python3 -c '{program}' 2>&1")).good();

    let control = String::from_utf8(control.unwrap().stdout).unwrap();
    assert_eq!(
        control,
        "fsetxattr new worked\nfsetxattr old worked\nsetxattr worked\nlsetxattr worked\n\
         ['user.link', 'user.new', 'user.old', 'user.path']\nb'x'\n\
         fremovexattr worked\nremovexattr worked\nlremovexattr worked\n"
    );
    assert_eq!(
        inside,
        "fsetxattr new 95\nfsetxattr old 95\nsetxattr 1\nlsetxattr 1\n\
         ['user.old']\nb'before'\n\
         fremovexattr 1\nremovexattr 1\nlremovexattr 1\n"
    );
}

/// What a command builds has the rules of the command, however it is started.
#[test]
fn built_program_in_a_listed_folder() {
    let f = Fixture::new();
    let token = f.root.join("home/token");
    let source = format!(
        "#include <stdio.h>\nint main(void) {{ puts(\"runs\"); \
         FILE *f = fopen(\"{}\", \"r\"); puts(f ? \"token\" : \"closed\"); return 0; }}\n",
        token.display()
    );
    std::fs::write(f.work().join("p.c"), source).unwrap();
    f.run("gcc p.c -o a.out 2>&1 || true; test -s a.out").good();
    let mode = std::fs::metadata(f.work().join("a.out")).unwrap().mode();
    assert_eq!(mode & 0o111, 0, "gcc cannot mark it");
    let ran = f.run(
        "python3 -c 'import os; os.fchmod(os.open(\"a.out\", os.O_RDONLY), 0o755)'; \
         ./a.out 2>/dev/null; echo $?",
    );
    assert_eq!(
        ran.good(),
        "126\n",
        "marked, but the folder does not allow it"
    );

    // The control: outside it finds the file.
    let out = Command::new(f.work().join("a.out")).output().unwrap();
    assert_eq!(out.stdout, b"runs\ntoken\n");
    let loader = "$(ls /lib64/ld-linux-x86-64.so.2 /lib/ld-linux-aarch64.so.1 2>/dev/null)";
    assert_eq!(f.run(&format!("{loader} ./a.out")).good(), "runs\nclosed\n");
    let in_memory = "python3 -c 'import os
fd = os.memfd_create(\"p\")
os.write(fd, open(\"a.out\", \"rb\").read())
os.execve(fd, [\"p\"], {})'";
    assert_eq!(f.run(in_memory).good(), "runs\nclosed\n");
}

/// What is left to a command in a folder it can only read.
#[test]
fn fchown_changes_the_group_in_a_read_folder() {
    let f = Fixture::new();
    let folder = f.root.join("only-read");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("file");
    std::fs::write(&file, "text").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap();
    let own = std::fs::metadata(&file).unwrap();
    let groups = Command::new("id").arg("-G").output().unwrap().stdout;
    let groups = String::from_utf8(groups).unwrap();
    let other = groups
        .split_whitespace()
        .map(|g| g.parse::<u32>().unwrap())
        .find(|g| *g != own.gid())
        .unwrap_or(own.gid());
    let run = |command: &str| {
        let mut job = f.command(command);
        let read_only = Folder {
            path: folder.clone(),
            access: Access::Read,
        };
        job.folders.push(Checked::new(read_only).unwrap());
        let (_stop, mut reports) = supervise::start(&program("host-supervise"), &job).unwrap();
        read(&mut reports).good()
    };
    let path = file.display();
    let owner = |uid: &str, gid: &str| {
        format!("python3 -c 'import os; os.fchown(os.open(\"{path}\", 0), {uid}, {gid})' 2>&1")
    };
    assert_eq!(run(&owner("-1", &other.to_string())), "");
    assert_eq!(std::fs::metadata(&file).unwrap().gid(), other);

    let refused = run(&format!("{} || true", owner("0", "-1")));
    assert!(refused.contains("PermissionError"), "{refused}");
    for change in [
        format!("echo x > {path}"),
        format!("echo x >> {path}"),
        format!("rm -f {path}"),
        format!("touch {}/new", folder.display()),
        format!("ln {path} {}/new", folder.display()),
    ] {
        run(&format!("({change}) 2>/dev/null; test $? -ne 0"));
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"text");
    assert_eq!(std::fs::metadata(&file).unwrap().uid(), own.uid());
    assert!(!Path::new(&folder.join("new")).exists());
}

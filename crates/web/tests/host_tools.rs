//! Contract tests of what a command can still do in the sandbox, and what it can only see.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::supervise::{Exit, Report};
use host::{Fixture, Ran};
use std::path::PathBuf;
use std::process::Command;

/// A command and a part of its output. Each is one entry of "Still working" in the spec.
const TOOLS: &[(&str, &str)] = &[
    ("df -h . | tee disk.txt && cat disk.txt", "Filesystem"),
    ("df -h .", "%"),
    ("free -m", "Mem:"),
    ("uptime", "load average"),
    ("vmstat", "procs"),
    ("lscpu", "Architecture:"),
    ("lsblk", "NAME"),
    ("nproc", ""),
    ("id -u", ""),
    ("ls /usr", "bin"),
    ("mkdir d; echo x > d/f; find d -type f", "d/f"),
    ("du -s .", "\t."),
    ("printf 'b\\na\\n' | sort", "a\nb\n"),
    ("echo 'a b' | awk '{print $2}'", "b\n"),
    ("echo old > s; sed -i s/old/new/ s && cat s", "new"),
    ("echo c > c1; cp -p c1 c2 && cat c2", "c\n"),
    ("echo m > m1; mv m1 m2 && cat m2", "m\n"),
    ("touch r; rm r && ls", "disk.txt"),
    ("ln -s /etc/passwd l; ln c1 hard && readlink l", "/etc/passwd\n"),
    ("touch t && touch t && echo ok", "ok\n"),
    ("seq 9 | gzip | gzip -d | tail -1", "9\n"),
    ("seq 9 | xz | xz -d | tail -1", "9\n"),
    ("tar cf d.tar d && tar tf d.tar", "d/f"),
    ("seq 100 | split -l 50 - part. && wc -l < part.ab", "50\n"),
    ("printf x | sha256sum", "2d711642b726b04401627ca9fbac32f5"),
    ("dd if=/dev/zero of=z bs=1K count=4 2>&1", "4096 bytes"),
    ("flock lock echo held", "held\n"),
    ("echo '{\"a\":1}' | jq .a", "1\n"),
    (
        "printf 'all:\\n\\t@echo made\\n' > Makefile; make",
        "made\n",
    ),
    (
        "touch log; tail ---disable-inotify -f log & sleep 0.3; echo late >> log; sleep 1.5",
        "late\n",
    ),
    ("cd repo && echo two > file && git diff", "+two"),
    (
        "vim -es -u NONE -c 's/new/vim/' -c wq s < /dev/null; cat s",
        "vim\n",
    ),
    ("perl -e 'print 6*7'", "42"),
    ("python3 -c 'print(1)'", "1\n"),
    (
        "python3 -c 'import subprocess; print(subprocess.check_output([\"echo\", \"sub\"]))'",
        "sub",
    ),
    (
        "python3 -c 'import asyncio
async def main():
    await asyncio.sleep(0); print(\"async\")
asyncio.run(main())'",
        "async\n",
    ),
    (
        "python3 -c 'from multiprocessing import get_context
p = get_context(\"fork\").Process(target=print, args=(\"forked\",))
p.start(); p.join(); assert p.exitcode == 0'",
        "forked\n",
    ),
    (
        "python3 -c 'from multiprocessing import get_context
p = get_context(\"spawn\").Process(target=print, args=(\"spawned\",))
p.start(); p.join(); assert p.exitcode == 0'",
        "spawned\n",
    ),
    (
        "python3 -c 'import sqlite3
c = sqlite3.connect(\"x.db\"); c.execute(\"create table t(a)\")
c.execute(\"insert into t values(5)\"); c.commit()
print(c.execute(\"select a from t\").fetchone())'",
        "(5,)\n",
    ),
    ("node -e 'console.log(6*7)'", "42\n"),
    (
        "node -e 'console.log(String(require(\"child_process\").execFileSync(\"echo\", [\"child\"])))'",
        "child\n",
    ),
    (
        "node -e 'new (require(\"worker_threads\").Worker)(\"console.log(\\\"worker\\\")\", {eval: true})'",
        "worker\n",
    ),
    (
        "echo 'int main(void){return 0;}' > p.c && gcc p.c -o p && test -s p && echo built",
        "built\n",
    ),
    ("ionice -c 3 echo idle", "idle\n"),
    ("taskset -c 0 echo pinned", "pinned\n"),
    ("cat <(echo substituted)", "substituted\n"),
    ("cat <<< here", "here\n"),
    (
        "coproc cat; echo co >&${COPROC[1]}; read -r x <&${COPROC[0]}; echo $x",
        "co\n",
    ),
    ("(echo background) & wait", "background\n"),
    ("nice -n 5 echo nicer", "nicer\n"),
];

/// AC37, the exception that the owner accepted: newer versions of these two tools do by default
/// what the sandbox refuses on purpose. `TOOLS` has the forms that work with every version.
struct Changed {
    command: &'static str,
    expected: &'static str,
    /// Prints which version is installed.
    version: &'static str,
    /// Only what is known to be refused. Any other version must work.
    is_refused: fn(&str) -> bool,
    is_known_refusal: fn(&Ran) -> bool,
}

const CHANGED: &[Changed] = &[
    // The one of uutils, in Ubuntu 26.04, needs inotify. The GNU one goes on without it.
    Changed {
        command: "touch log; tail -f log & sleep 0.3; echo late >> log; sleep 1.5",
        expected: "late\n",
        version: "tail --version",
        is_refused: |version| version.starts_with("tail (uutils coreutils) "),
        // Exit code 0 is the one of the last `sleep`; `tail` runs in the background.
        is_known_refusal: |ran| {
            ended_with(ran, 0) && ran.output == "tail: Operation not permitted (os error 1)\n"
        },
    },
    // Since 3.14 Python starts processes through a Unix socket.
    Changed {
        command: "python3 -c 'from multiprocessing import Process
p = Process(target=print, args=(\"process\",)); p.start(); p.join(); assert p.exitcode == 0'",
        expected: "process\n",
        version: "python3 -c 'import sys; print(sys.version_info >= (3, 14))'",
        is_refused: |version| version == "True\n",
        // The lines between name the place in Python's own files, which differs by version.
        is_known_refusal: |ran| {
            ended_with(ran, 1)
                && ran.output.contains("/multiprocessing/forkserver.py\"")
                && ran.output.contains("socket.socket(socket.AF_UNIX)")
                && ran
                    .output
                    .ends_with("\nPermissionError: [Errno 1] Operation not permitted\n")
        },
    },
];

fn ended_with(ran: &Ran, code: i32) -> bool {
    let ended = Report::Ended {
        exit: Some(Exit::Code(code)),
        left: 0,
    };
    ran.last == Some(ended)
}

/// A folder `repo` with one commit, in the work folder.
fn repo(f: &Fixture) -> PathBuf {
    let repo = f.work().join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("file"), "one\n").unwrap();
    let git = "git init -q && git add file && \
               git -c user.name=t -c user.email=t@localhost commit -qm one";
    let made = Command::new("bash")
        .args(["-c", git])
        .current_dir(&repo)
        .env("HOME", &f.root)
        .status();
    assert!(made.unwrap().success());
    repo
}

/// AC1, AC37. All are tried before the test fails, so that one run names every problem.
#[test]
fn tools_of_the_spec_still_work() {
    let f = Fixture::new();
    repo(&f);

    let mut problems = Vec::new();
    for (command, expected) in TOOLS {
        let ran = f.run(command);
        if !ended_with(&ran, 0) || !ran.output.contains(expected) {
            problems.push(format!("{command}\n  {ran:?}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let id = Command::new("id").arg("-u").output().unwrap().stdout;
    assert_eq!(f.run("id -u").good().as_bytes(), id);
    assert!(f.work().join("disk.txt").exists());
}

/// `git` ends when a settings file of the machine exists and is closed, as `/etc/gitconfig` is for a
/// command. This machine may have none, so another closed file stands for it.
#[test]
fn git_does_not_ask_for_the_closed_settings_of_the_machine() {
    let f = Fixture::new();
    std::fs::write(repo(&f).join("file"), "two\n").unwrap();
    let settings = f.root.join("gitconfig");
    std::fs::write(&settings, "[user]\n\tname = machine\n").unwrap();
    let ask = format!(
        "export GIT_CONFIG_SYSTEM={}; cd repo; git diff --name-only 2>&1",
        settings.display()
    );

    let as_it_is = f.run(&ask);
    let when_git_asks = f.run(&format!("unset GIT_CONFIG_NOSYSTEM; {ask}"));

    assert!(
        when_git_asks.output.contains("Permission denied") && ended_with(&when_git_asks, 128),
        "{when_git_asks:?}"
    );
    assert_eq!(as_it_is.good(), "file\n");
}

/// AC37. The refusal is compared too, so that a change of a tool or of the sandbox is noticed.
#[test]
fn changed_tools_work_or_give_the_known_refusal() {
    let f = Fixture::new();
    let mut problems = Vec::new();
    for tool in CHANGED {
        let version = f.run(tool.version).good();
        let ran = f.run(tool.command);
        let is_good = if (tool.is_refused)(&version) {
            (tool.is_known_refusal)(&ran)
        } else {
            ended_with(&ran, 0) && ran.output.contains(tool.expected)
        };
        if !is_good {
            problems.push(format!("{}\n  {version}  {ran:?}", tool.command));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// AC38: names below `/etc` and of a process can be listed, but not read.
#[test]
fn names_can_be_listed_and_content_cannot_be_read() {
    let f = Fixture::new();
    let pid = f.hub.id();
    // Not on the read list, and every user can read it outside.
    let closed = ["/etc/environment", "/etc/fstab", "/etc/adduser.conf"]
        .into_iter()
        .find(|p| std::fs::read(p).is_ok())
        .expect("a file in /etc to try");
    let name = closed.trim_start_matches("/etc/");
    assert!(f.run("ls /etc").good().lines().any(|l| l == name));
    let folder = std::fs::read_dir("/etc/ssl").unwrap().next().unwrap();
    let below = folder.unwrap().file_name().into_string().unwrap();
    assert!(f.run("ls /etc/ssl").good().lines().any(|l| l == below));
    let names = f.run(&format!("ls /proc/{pid}")).good();
    assert!(names.lines().any(|l| l == "cmdline"), "{names}");

    let mut paths = vec![closed.to_owned()];
    for name in ["cmdline", "status", "comm", "environ"] {
        paths.push(format!("/proc/{pid}/{name}"));
        std::fs::read(&paths[paths.len() - 1]).expect("it can be read outside");
    }
    for path in paths {
        let ran = f.run(&format!("cat {path}; echo exit $?"));
        assert_eq!(
            ran.good(),
            format!("cat: {path}: Permission denied\nexit 1\n")
        );
    }
    for link in ["exe", "cwd", "fd/0"] {
        let path = format!("/proc/{pid}/{link}");
        std::fs::read_link(&path).expect("it can be read outside");
        let ran = f.run(&format!("readlink {path}; echo exit $?"));
        assert_eq!(ran.good(), "exit 1\n", "{path}");
    }
}

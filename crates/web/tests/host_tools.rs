//! Contract tests of what a command can still do in the sandbox, and what it can only see.
#![cfg(target_os = "linux")]

mod host;

use host::Fixture;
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
        "touch log; tail -f log & sleep 0.3; echo late >> log; sleep 1.5",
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
        "python3 -c 'from multiprocessing import Process
p = Process(target=print, args=(\"process\",)); p.start(); p.join(); assert p.exitcode == 0'",
        "process\n",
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

/// AC1, AC37. All are tried before the test fails, so that one run names every problem.
#[test]
fn tools_of_the_spec_still_work() {
    let f = Fixture::new();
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

    let mut problems = Vec::new();
    for (command, expected) in TOOLS {
        let ran = f.run(command);
        let shown = format!("{ran:?}");
        let is_good = shown.contains("exit: Some(Code(0)), left: 0");
        if !is_good || !ran.output.contains(expected) {
            problems.push(format!("{command}\n  {shown}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let id = Command::new("id").arg("-u").output().unwrap().stdout;
    assert_eq!(f.run("id -u").good().as_bytes(), id);
    assert!(f.work().join("disk.txt").exists());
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

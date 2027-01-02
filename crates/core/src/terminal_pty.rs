//! The shell of Terminal view in a pseudo-terminal (PTY). The hub holds the master end: one thread
//! reads it into a ring of the last output, one writes what is typed. Nothing here is logged.

use crate::terminal::{Pty, HANGUP_MS, KEPT_OUTPUT_BYTES};
use crate::{home, keychain};
use rustix::process::{kill_process_group, waitid, Pid, Signal, WaitId, WaitIdOptions};
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
use rustix::termios::{tcgetattr, tcgetpgrp, tcsetwinsize, LocalModes, Winsize};
use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

/// What the page shows: `xterm.js`, whatever the hub itself was started in.
const TERM: &str = "xterm-256color";
/// Inputs that may wait for a program that does not read.
const WAITING_INPUTS: usize = 16;
/// After SIGKILL, for the system to end the programs.
const KILLED: Duration = Duration::from_secs(2);
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// The variables of the shell, from those of the hub: exactly the list of the security chapter.
/// They name places and hold no secret.
pub fn shell_env(hub_env: &[(String, String)]) -> Vec<(String, String)> {
    const PERSON: [&str; 6] = ["LOGNAME", "SHELL", "LANG", "TMPDIR", "TZ", "USER"];
    let passes = |name: &str| match name {
        // A release build does not read it.
        "DTECH_AIDLC_FAKE_KEYCHAIN" => cfg!(debug_assertions),
        _ => {
            PERSON.contains(&name)
                || name.starts_with("LC_")
                || keychain::is_place(name)
                || home::is_place(name)
        }
    };
    let mut env: Vec<(String, String)> = hub_env
        .iter()
        .filter(|(name, _)| passes(name))
        .cloned()
        .collect();
    env.push(("TERM".into(), TERM.into()));
    env
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl From<Size> for Winsize {
    fn from(size: Size) -> Winsize {
        Winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        }
    }
}

// Output

/// What a reader at some position gets.
#[derive(Debug, PartialEq, Eq)]
pub enum Output {
    /// The bytes from the position on, and the position after them.
    Bytes { bytes: Vec<u8>, position: u64 },
    /// The position is not in the ring any more; reading can go on from `start`.
    Gone { start: u64 },
}

/// The last output of the terminal. A position counts all bytes since the terminal opened.
#[derive(Debug, Default)]
struct Ring {
    kept: VecDeque<u8>,
    end: u64,
}

impl Ring {
    fn push(&mut self, bytes: &[u8]) {
        self.kept.extend(bytes);
        self.end += bytes.len() as u64;
        let over = self.kept.len().saturating_sub(KEPT_OUTPUT_BYTES);
        self.kept.drain(..over);
    }

    fn from(&self, position: u64, at_most: usize) -> Output {
        let start = self.end - self.kept.len() as u64;
        if position < start || position > self.end {
            return Output::Gone { start };
        }
        let skip = (position - start) as usize;
        let bytes: Vec<u8> = self.kept.range(skip..).take(at_most).copied().collect();
        Output::Bytes {
            position: position + bytes.len() as u64,
            bytes,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// The shell

/// An open terminal with its shell. Dropping it closes it.
pub struct Shell {
    master: Arc<File>,
    /// Also the number of its session and process group.
    pid: Pid,
    /// Waited for only when its session is empty, so that no other process gets its number.
    child: Mutex<Option<Child>>,
    input: SyncSender<Vec<u8>>,
    ring: Arc<Mutex<Ring>>,
    has_line_editor: bool,
}

impl Shell {
    /// Starts the shell named by `SHELL` in `env`, else `/bin/sh`, in `folder` with exactly the
    /// variables `env`. `on_output` is called after each new output and at its end.
    pub fn open(
        env: &[(String, String)],
        folder: &Path,
        size: Size,
        on_output: impl Fn() + Send + 'static,
    ) -> io::Result<Shell> {
        let (master, child) = {
            // No other terminal may start between opening the master and its close-on-exec flag.
            static STARTS: Mutex<()> = Mutex::new(());
            let _one_at_a_time = lock(&STARTS);
            let master = open_master()?;
            tcsetwinsize(&master, size.into())?;
            let child = start(env, folder, &master)?;
            (Arc::new(File::from(master)), child)
        };
        let ring = Arc::<Mutex<Ring>>::default();
        let (input, inputs) = sync_channel(WAITING_INPUTS);
        let shell = Shell {
            pid: Pid::from_child(&child),
            child: Mutex::new(Some(child)),
            master: Arc::clone(&master),
            input,
            ring: Arc::clone(&ring),
            has_line_editor: has_line_editor(program(env)),
        };
        let reader = Arc::clone(&master);
        std::thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || read_all(&reader, &ring, on_output))?;
        std::thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || write_all(&master, &inputs))?;
        Ok(shell)
    }

    pub fn resize(&self, size: Size) -> io::Result<()> {
        Ok(tcsetwinsize(&self.master, size.into())?)
    }

    /// The output from `position` on, at most `at_most` bytes of it.
    pub fn output(&self, position: u64, at_most: usize) -> Output {
        lock(&self.ring).from(position, at_most)
    }

    /// The position after the newest output.
    pub fn position(&self) -> u64 {
        lock(&self.ring).end
    }

    /// Whether the shell is one that always comes to [`edits_a_line`](Self::edits_a_line).
    pub fn has_line_editor(&self) -> bool {
        self.has_line_editor
    }

    /// Whether the shell edits a line at its prompt, as bash, zsh and fish do. A shell that still
    /// reads its start files does not.
    pub fn edits_a_line(&self) -> bool {
        self.shell_reads()
            && tcgetattr(&self.master).is_ok_and(|t| !t.local_modes.contains(LocalModes::ICANON))
    }

    /// The process group that has the terminal now.
    pub fn foreground(&self) -> Option<u32> {
        let group = tcgetpgrp(&self.master).ok()?;
        u32::try_from(group.as_raw_pid()).ok()
    }

    /// The program that has the terminal now, with its arguments; none while the shell reads.
    pub fn foreground_command(&self) -> Option<Vec<String>> {
        let group = self
            .foreground()
            .filter(|g| *g != self.pid.as_raw_pid().unsigned_abs())?;
        let pid = sysinfo::Pid::from_u32(group);
        let mut system = System::new().ok()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
        );
        let arguments = system.process(pid)?.cmd().iter();
        Some(
            arguments
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
        )
    }

    /// Whether the program `pid` runs in this terminal.
    pub fn has(&self, pid: u32) -> bool {
        let pid = i32::try_from(pid).ok().and_then(Pid::from_raw);
        pid.is_some_and(|p| rustix::process::getsid(Some(p)).is_ok_and(|s| s == self.pid))
    }

    /// Whether the shell itself has ended, for example after `exit`.
    pub fn has_ended(&self) -> bool {
        if lock(&self.child).is_none() {
            return true;
        }
        let only_look = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        matches!(waitid(WaitId::Pid(self.pid), only_look), Ok(Some(_)))
    }

    /// Ends every program of the terminal: SIGHUP, and SIGKILL for what is left after 5 seconds.
    /// A program that left the session on purpose goes on.
    pub fn close(&self) {
        let mut child = lock(&self.child);
        let Some(mut shell) = child.take() else {
            return;
        };
        let hangup = Duration::from_millis(HANGUP_MS.unsigned_abs());
        // A stopped program gets its SIGHUP only when it goes on.
        if !self.end_programs(&[Signal::HUP, Signal::CONT], hangup) {
            self.end_programs(&[Signal::KILL], KILLED);
        }
        let _ = shell.kill();
        let _ = shell.wait();
    }

    /// Sends `signals` to each process group of the session once, also to one that appears while
    /// waiting. Whether all ended within `limit`.
    fn end_programs(&self, signals: &[Signal], limit: Duration) -> bool {
        let start = Instant::now();
        let mut told = BTreeSet::new();
        loop {
            let groups = self.groups();
            if groups.is_empty() {
                return true;
            }
            for group in groups {
                if told.insert(group) {
                    for signal in signals {
                        // It may have ended just now.
                        let _ = Pid::from_raw(group).map(|g| kill_process_group(g, *signal));
                    }
                }
            }
            if start.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }

    /// The process groups of the session that still have a running program. When the system does not
    /// list its programs: the two groups that are known, so that they are ended by force.
    fn groups(&self) -> BTreeSet<i32> {
        let Ok(mut system) = System::new() else {
            let foreground = tcgetpgrp(&self.master).unwrap_or(self.pid);
            return [self.pid, foreground].map(Pid::as_raw_pid).into();
        };
        let nothing_more = ProcessRefreshKind::nothing().without_tasks();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, nothing_more);
        let session = self.pid.as_raw_pid().unsigned_abs();
        system
            .processes()
            .values()
            .filter(|p| p.session_id().is_some_and(|s| s.as_u32() == session))
            .filter(|p| !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead))
            .filter_map(|p| Pid::from_raw(i32::try_from(p.pid().as_u32()).ok()?))
            .filter_map(|p| rustix::process::getpgid(Some(p)).ok())
            .map(Pid::as_raw_pid)
            .collect()
    }
}

impl Pty for Shell {
    /// Never waits: input for a program that does not read is refused when too much is waiting.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        self.input.try_send(bytes.to_vec()).map_err(|e| match e {
            TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
            TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe.into(),
        })
    }

    fn shell_reads(&self) -> bool {
        tcgetpgrp(&self.master).is_ok_and(|group| group == self.pid)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.close();
    }
}

fn open_master() -> io::Result<OwnedFd> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY;
    #[cfg(target_os = "linux")]
    let master = openpt(flags | OpenptFlags::CLOEXEC)?;
    // macOS has no such flag. A program that the hub starts elsewhere between these two calls
    // inherits the master, and the terminal does not see its end before that program ends.
    // `close` does not depend on it: it looks for the programs of the session.
    #[cfg(not(target_os = "linux"))]
    let master = {
        let master = openpt(flags)?;
        rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC)?;
        master
    };
    grantpt(&master)?;
    unlockpt(&master)?;
    Ok(master)
}

/// The shell of a terminal with the variables `env`.
fn program(env: &[(String, String)]) -> &str {
    env.iter()
        .find(|(name, value)| name == "SHELL" && !value.is_empty())
        .map_or("/bin/sh", |(_, value)| value)
}

fn has_line_editor(shell: &str) -> bool {
    let name = Path::new(shell).file_name().and_then(OsStr::to_str);
    matches!(name, Some("bash" | "zsh" | "fish"))
}

fn start(env: &[(String, String)], folder: &Path, master: &OwnedFd) -> io::Result<Child> {
    const NO_CONTROLLING_TERMINAL: i32 = rustix::fs::OFlags::NOCTTY.bits() as i32;
    let name = ptsname(master, Vec::new())?;
    let terminal = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(NO_CONTROLLING_TERMINAL)
        .open(OsStr::from_bytes(name.as_bytes()))?;
    let mut command = Command::new(program(env));
    command
        .arg("-i")
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .current_dir(folder)
        .stdin(Stdio::from(terminal.try_clone()?))
        .stdout(Stdio::from(terminal.try_clone()?))
        .stderr(Stdio::from(terminal.try_clone()?));
    // On Linux a login shell would read `/etc/profile`, and Debian's replaces `PATH`.
    #[cfg(target_os = "macos")]
    command.arg("-l");
    // SAFETY: the closure runs in the child between `fork` and `exec`. It makes two system calls,
    // `setsid` and `ioctl(TIOCSCTTY)`, which are async-signal-safe. It takes no lock, allocates
    // nothing and touches no memory of the parent: `terminal` is its own open file.
    unsafe {
        command.pre_exec(move || {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(&terminal)?;
            Ok(())
        });
    }
    // Dropping `command` closes the last copy of `terminal` in the hub.
    command.spawn()
}

/// Until no program has the terminal open.
fn read_all(mut master: &File, ring: &Mutex<Ring>, on_output: impl Fn()) {
    let mut buffer = [0; 16 * 1024];
    loop {
        match master.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => lock(ring).push(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            // Linux says so with `EIO`.
            Err(_) => break,
        }
        on_output();
    }
    on_output();
}

fn write_all(mut master: &File, inputs: &Receiver<Vec<u8>>) {
    while let Ok(bytes) = inputs.recv() {
        if master.write_all(&bytes).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    const SIZE: Size = Size { cols: 80, rows: 24 };

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!("dtech-pty-{name}-{}", util::uniq()));
            std::fs::create_dir_all(&path).unwrap();
            Folder(path.canonicalize().unwrap())
        }

        /// A shell without start files of the person, with `more` in the environment of the hub.
        fn shell(&self, more: &[(&str, &str)]) -> Shell {
            let mut hub_env = vec![
                ("PATH".to_owned(), std::env::var("PATH").unwrap()),
                ("HOME".to_owned(), self.0.display().to_string()),
                ("SHELL".to_owned(), "/bin/sh".to_owned()),
            ];
            hub_env.extend(more.iter().map(|(k, v)| ((*k).into(), (*v).into())));
            Shell::open(&shell_env(&hub_env), &self.0, SIZE, || {}).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn text(shell: &Shell) -> String {
        match shell.output(0, usize::MAX) {
            Output::Bytes { bytes, .. } => String::from_utf8_lossy(&bytes).into_owned(),
            gone => panic!("{gone:?}"),
        }
    }

    fn wait_for(what: &str, mut is_so: impl FnMut() -> bool) {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn type_line(shell: &Shell, line: &str) {
        shell.write(format!("{line}\r").as_bytes()).unwrap();
    }

    fn pairs(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| ((*n).to_owned(), format!("value of {n}")))
            .collect()
    }

    #[test]
    fn shell_env_has_the_listed_names_and_no_others() {
        let listed = [
            "HOME",
            "USER",
            "LOGNAME",
            "SHELL",
            "PATH",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TMPDIR",
            "TZ",
            "DTECH_AIDLC_HOME",
            "DTECH_AIDLC_SECRET_DIR",
            "CLAUDE_CONFIG_DIR",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_RUNTIME_DIR",
            "DTECH_AIDLC_FAKE_KEYCHAIN",
        ];
        let mut hub_env = pairs(&listed);
        hub_env.extend(pairs(&[
            "TERM",
            "DTECH_AIDLC_CLAUDE",
            "DTECH_AIDLC_TELEMETRY",
            "DTECH_AIDLC_GH",
            "DTECH_AIDLC_INTENT",
            "CLAUDECODE",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "SSH_AUTH_SOCK",
        ]));

        let env = shell_env(&hub_env);

        let mut expected = pairs(&listed);
        expected.push(("TERM".into(), "xterm-256color".into()));
        assert_eq!(env, expected);
    }

    #[test]
    fn shell_sees_the_keyring_variables_of_the_hub() {
        let folder = Folder::new("keyring");
        let shell = folder.shell(&[
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/test/bus"),
            ("XDG_RUNTIME_DIR", "/run/test"),
            ("ANTHROPIC_API_KEY", "sk-test-not-for-the-shell"),
        ]);

        type_line(&shell, "env > seen; echo done > ended");
        wait_for("end of env", || folder.0.join("ended").exists());

        let seen = std::fs::read_to_string(folder.0.join("seen")).unwrap();
        assert!(seen.contains("DBUS_SESSION_BUS_ADDRESS=unix:path=/run/test/bus\n"));
        assert!(seen.contains("XDG_RUNTIME_DIR=/run/test\n"));
        assert!(!seen.contains("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn shell_writes_a_file_as_the_same_user() {
        let folder = Folder::new("file");
        let shell = folder.shell(&[]);

        type_line(&shell, "echo hello > made");
        let made = folder.0.join("made");
        wait_for("file", || {
            std::fs::read_to_string(&made).is_ok_and(|t| t == "hello\n")
        });

        let (file, own) = (made.metadata().unwrap(), folder.0.metadata().unwrap());
        assert_eq!(file.uid(), own.uid());
    }

    #[test]
    fn resize_reaches_the_shell() {
        let folder = Folder::new("resize");
        let shell = folder.shell(&[]);

        type_line(&shell, "stty size");
        wait_for("first size", || text(&shell).contains("24 80"));
        shell
            .resize(Size {
                cols: 101,
                rows: 33,
            })
            .unwrap();
        type_line(&shell, "stty size");

        wait_for("new size", || text(&shell).contains("33 101"));
    }

    #[test]
    fn shell_reads_only_while_no_program_runs() {
        let folder = Folder::new("foreground");
        let shell = folder.shell(&[]);
        wait_for("prompt", || shell.shell_reads() && shell.position() > 0);

        type_line(&shell, "cat");
        wait_for("program", || !shell.shell_reads());
        assert_ne!(shell.foreground(), Some(shell.pid.as_raw_pid() as u32));
        assert_eq!(shell.foreground_command(), Some(vec!["cat".to_owned()]));
        assert!(shell.has(shell.foreground().unwrap()));
        assert!(!shell.has(std::process::id()));
        shell.write(b"\x03").unwrap();

        wait_for("shell", || shell.shell_reads());
        assert!(!shell.has_ended());
        type_line(&shell, "exit");
        wait_for("end", || shell.has_ended());
    }

    #[test]
    fn close_with_a_program_that_ignores_hangup_ends_it_within_10_seconds() {
        let folder = Folder::new("close");
        let shell = folder.shell(&[]);
        type_line(
            &shell,
            "sh -c 'trap \"\" HUP; echo $$ > pid; while :; do sleep 1; done'",
        );
        let pid = folder.0.join("pid");
        wait_for("program", || {
            std::fs::read_to_string(&pid).is_ok_and(|t| t.ends_with('\n'))
        });
        assert!(shell.groups().len() >= 2);

        let start = Instant::now();
        shell.close();

        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(shell.groups(), BTreeSet::new());
        let pid = std::fs::read_to_string(&pid).unwrap();
        let program = Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        wait_for("end of the program", || {
            rustix::process::test_kill_process(program).is_err()
        });
    }

    #[test]
    fn close_ends_a_stopped_and_a_background_program_without_waiting() {
        let folder = Folder::new("stopped");
        let shell = folder.shell(&[]);
        type_line(&shell, "sleep 600 &");
        type_line(&shell, "sleep 601");
        wait_for("both programs", || {
            shell.groups().len() == 3 && !shell.shell_reads()
        });
        shell.write(b"\x1a").unwrap();
        wait_for("shell", || shell.shell_reads());

        let start = Instant::now();
        shell.close();

        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!(shell.groups(), BTreeSet::new());
    }

    #[test]
    fn write_to_a_program_that_does_not_read_is_refused_and_does_not_wait() {
        let folder = Folder::new("full");
        let shell = folder.shell(&[]);
        type_line(&shell, "stty raw; sleep 600");
        wait_for("program", || !shell.shell_reads());

        let much = vec![b'x'; 64 * 1024];
        let refused = (0..=WAITING_INPUTS + 2).find_map(|_| shell.write(&much).err());

        assert_eq!(refused.unwrap().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn ring_over_1_mib_drops_the_oldest() {
        let mut ring = Ring::default();
        ring.push(b"oldest");
        ring.push(&vec![b'x'; KEPT_OUTPUT_BYTES - 3]);
        ring.push(b"new");

        let end = 6 + KEPT_OUTPUT_BYTES as u64;
        assert_eq!(ring.kept.len(), KEPT_OUTPUT_BYTES);
        assert_eq!(ring.from(5, 10), Output::Gone { start: 6 });
        assert_eq!(ring.from(end + 1, 10), Output::Gone { start: 6 });
        assert_eq!(
            ring.from(end - 3, 2),
            Output::Bytes {
                bytes: b"ne".to_vec(),
                position: end - 1
            }
        );
        assert_eq!(
            ring.from(end, 10),
            Output::Bytes {
                bytes: Vec::new(),
                position: end
            }
        );
    }
}

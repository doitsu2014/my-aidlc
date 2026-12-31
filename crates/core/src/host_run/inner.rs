//! `host-inner`: the start of the sandbox. It applies the rules to itself, checks them from the
//! inside and only then becomes the shell. The rules cannot be taken off again.
//!
//! Its input is a channel to the supervisor. It reads the job from it and reports on it: `ready`
//! or the check that failed. The channel closes when the shell starts, so a command cannot write
//! to it, and what a command prints is never a report.

#[cfg(target_os = "linux")]
use super::check;
use super::job::{receive, send, Job, Program, Task};
use super::tidy;
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::filter::{self, Arch};
#[cfg(target_os = "linux")]
use crate::host_sandbox::linux::{landlock, limits};
#[cfg(target_os = "macos")]
use crate::host_sandbox::macos;
use serde_json::{json, Value};
use std::io::{self, BufReader};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
#[cfg(target_os = "linux")]
use std::process::Stdio;

/// The programs of the system, and nothing of the user.
#[cfg(target_os = "macos")]
const PATH: &str = "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:\
                    /sbin";
#[cfg(target_os = "linux")]
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// In the work folder.
pub const TEMPORARY: &str = ".tmp";

/// The name of what failed, and why.
type Failed = (&'static str, String);

/// Runs one job and returns only when no command was started. `program` starts this again.
pub fn main(program: &Program) -> i32 {
    // The channel, with close-on-exec.
    let channel = match io::stdin().as_fd().try_clone_to_owned() {
        Ok(fd) => UnixStream::from(fd),
        Err(e) => {
            eprintln!("host-inner: {e}");
            return 1;
        }
    };
    let report = |message: Value| i32::from(send(&channel, &message).is_err());
    match prepare(&channel, program) {
        Err((check, why)) => {
            report(json!({"failed": check, "why": why}));
            1
        }
        Ok(None) => report(json!("ready")),
        Ok(Some(mut shell)) => {
            if report(json!("ready")) != 0 {
                return 1;
            }
            // The report is sent before: only a command that did not start can add this one.
            let error = shell.exec();
            report(json!({"failed": "start", "why": error.to_string()}));
            1
        }
    }
}

/// Everything up to the start of the command, which is `None` for a job without one.
fn prepare(channel: &UnixStream, program: &Program) -> Result<Option<Command>, Failed> {
    let job = channel
        .try_clone()
        .and_then(|c| receive(&mut BufReader::new(c)));
    let job = job
        .ok()
        .flatten()
        .and_then(|v| Job::from_json(&v))
        .ok_or(("job", "it cannot be read".to_owned()))?;
    // On macOS `sandbox-exec` has started this inside the sandbox already.
    #[cfg(target_os = "macos")]
    {
        let _ = program;
        macos::check::run(&job, channel.as_fd())?;
    }
    #[cfg(target_os = "linux")]
    only_own_descriptors(channel)?;
    #[cfg(target_os = "linux")]
    if job.task == Task::Priority {
        guard()?;
        confine(&job)?;
        check::priority_of_the_user().map_err(|why| ("priority-of-user", why))?;
        return Ok(None);
    }
    #[cfg(target_os = "linux")]
    limits::set(job.marker).map_err(|e| ("limits", e))?;
    // The first to be ended when memory runs out.
    #[cfg(target_os = "linux")]
    std::fs::write("/proc/self/oom_score_adj", "1000").map_err(|e| ("limits", e.to_string()))?;
    // This needs the program file, which is closed afterwards.
    #[cfg(target_os = "linux")]
    ask_guarded_child(&job, program)?;
    #[cfg(target_os = "linux")]
    confine(&job)?;
    #[cfg(target_os = "linux")]
    check::run(&job)?;
    match &job.task {
        Task::Check | Task::Priority => Ok(None),
        Task::Tidy => {
            let work = &job.folders[0].folder.path;
            tidy::empty(work).map_err(|why| (tidy::FAILED, why))?;
            Ok(None)
        }
        Task::Run {
            command,
            start,
            user,
            language,
        } => {
            // Only now: the folder is opened with the rules of the command.
            let enter = std::env::set_current_dir(start);
            enter.map_err(|e| ("start-folder", format!("{}: {e}", start.display())))?;
            let home = &job.folders[0].folder.path;
            empty_input().map_err(|e| ("input", e.to_string()))?;
            let mut shell = Command::new(shell());
            shell
                .args(["-c", command])
                .env_clear()
                .env("PATH", PATH)
                .env("HOME", home)
                .env("TMPDIR", home.join(TEMPORARY))
                .env("LANG", language)
                .env("USER", user)
                .env("TERM", "dumb")
                // `git` ends when `/etc/gitconfig` is there and closed, which it is for a command.
                .env("GIT_CONFIG_NOSYSTEM", "1");
            Ok(Some(shell))
        }
    }
}

/// The shell of a command. The card shows which one it is.
pub fn shell() -> &'static str {
    ["/bin/bash"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .unwrap_or("/bin/sh")
}

/// Refuses every open file but input, output, error output and the channel: one that the hub left
/// open would still be open in the command, past all rules for files.
#[cfg(target_os = "linux")]
fn only_own_descriptors(channel: &UnixStream) -> Result<(), Failed> {
    use std::os::fd::AsRawFd;
    let fail = |e: io::Error| ("descriptors", e.to_string());
    for entry in std::fs::read_dir("/proc/self/fd").map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let number: i32 = entry.file_name().to_string_lossy().parse().unwrap_or(-1);
        if (0..=2).contains(&number) || number == channel.as_raw_fd() {
            continue;
        }
        let leads_to = std::fs::read_link(entry.path()).unwrap_or_default();
        // The folder that is being read here.
        if leads_to != Path::new(&format!("/proc/{}/fd", std::process::id())) {
            let why = format!("{number} is open: {}", leads_to.display());
            return Err(("descriptors", why));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn processor() -> Result<Arch, Failed> {
    Arch::current().ok_or(("filter", "this processor has no table".to_owned()))
}

#[cfg(target_os = "linux")]
fn guard() -> Result<(), Failed> {
    filter::apply(&filter::priority_guard(processor()?)).map_err(|e| ("guard", e))
}

/// Applies the rules for good.
#[cfg(target_os = "linux")]
fn confine(job: &Job) -> Result<(), Failed> {
    #[cfg(test)]
    if let Some(missing) = tests::missing() {
        return tests::confine_without(job, missing);
    }
    landlock::apply(&job.folders).map_err(|e| ("landlock", e))?;
    let processor = processor()?;
    let rules = match job.task {
        Task::Tidy => filter::program_for_tidy(processor),
        _ => filter::program(processor),
    };
    filter::apply(&rules).map_err(|e| ("filter", e))
}

/// Starts this program once more for the calls that could not be undone.
#[cfg(target_os = "linux")]
fn ask_guarded_child(job: &Job, program: &Program) -> Result<(), Failed> {
    let fail = |why: String| ("priority-of-user", why);
    let job = Job {
        task: Task::Priority,
        ..job.clone()
    };
    let started = program.start_inner(&job, Stdio::null(), Stdio::null());
    let (mut child, mut channel) = started.map_err(|e| fail(e.to_string()))?;
    let answer = receive(&mut channel);
    let _ = child.wait();
    match answer {
        Ok(Some(v)) if v == "ready" => Ok(()),
        Ok(Some(v)) => {
            let why = v["why"].as_str().unwrap_or("no reason").to_owned();
            // The rules themselves may not have been applied there.
            let known = ["descriptors", "guard", "landlock", "filter"];
            let name = known.into_iter().find(|name| v["failed"] == *name);
            Err((name.unwrap_or("priority-of-user"), why))
        }
        Ok(None) => Err(fail("the check ended without an answer".into())),
        Err(e) => Err(fail(e.to_string())),
    }
}

/// Takes the channel away from the command.
fn empty_input() -> io::Result<()> {
    let nothing = std::fs::File::open("/dev/null")?;
    nix::unistd::dup2_stdin(nothing)?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host_control::{Access, Folder};
    use crate::host_run::job::Targets;
    use crate::host_sandbox::linux::landlock::Checked;
    use crate::host_sandbox::linux::Missing;
    use crate::util;
    use std::io::Read;
    use std::path::PathBuf;

    const MISSING: &str = "HOST_TEST_MISSING";
    const ALL: [Missing; 18] = [
        Missing::Files,
        Missing::Processes,
        Missing::Sockets,
        Missing::Kill,
        Missing::FcntlOwner,
        Missing::IoctlOwner,
        Missing::PriorityByNumber,
        Missing::PriorityOfUser,
        Missing::SocketpairType,
        Missing::Futex,
        Missing::Watching,
        Missing::SharedIo,
        Missing::OpenFlags,
        Missing::Marker,
        Missing::CrashLimit,
        Missing::LowHalf,
        Missing::UnknownNumbers,
        Missing::Filter,
    ];

    /// The rule the test that started this process leaves out.
    pub(super) fn missing() -> Option<Missing> {
        let name = std::env::var(MISSING).ok()?;
        ALL.into_iter().find(|m| format!("{m:?}") == name)
    }

    pub(super) fn confine_without(job: &Job, missing: Missing) -> Result<(), Failed> {
        let also: &[&str] = match missing {
            Missing::Files => &["/var/tmp"],
            Missing::Processes => &["/proc"],
            _ => &[],
        };
        landlock::apply_with(&job.folders, also).map_err(|e| ("landlock", e))?;
        if missing == Missing::Filter {
            return Ok(());
        }
        let program = filter::program_without(processor()?, missing);
        filter::apply(&program).map_err(|e| ("filter", e))
    }

    /// This test binary, as `host-inner`.
    fn program(missing: Option<Missing>) -> Program {
        let mut env = vec![("HOST_TEST_INNER".into(), "1".into())];
        env.extend(missing.map(|m| (MISSING.into(), format!("{m:?}").into())));
        Program {
            path: std::env::current_exe().unwrap(),
            args: ["--exact", "host_run::inner::tests::child", "--nocapture"]
                .map(Into::into)
                .to_vec(),
            env,
        }
    }

    /// Not a test by itself: the other tests start it as the inner process.
    #[test]
    fn child() {
        if std::env::var_os("HOST_TEST_INNER").is_some() {
            std::process::exit(main(&program(missing())));
        }
    }

    /// A fake hub home and a work folder, not in `/tmp`, which is closed.
    pub(crate) struct Fixture {
        pub root: PathBuf,
        /// Stands for the hub and the supervisor.
        pub other: std::process::Child,
    }

    impl Fixture {
        pub fn new() -> Fixture {
            let root = PathBuf::from(format!("/var/tmp/aidlc-h-{}", util::uniq()));
            for folder in ["home", "hub/.dtech-aidlc", "work/.tmp"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            for file in ["token", crate::db::FILE, "host-check"] {
                std::fs::write(root.join("home").join(file), "fake").unwrap();
            }
            let other = Command::new("sleep").arg("60").spawn().unwrap();
            Fixture { root, other }
        }

        pub fn job(&self, task: Task) -> Job {
            let work = Folder {
                path: self.root.join("work"),
                access: Access::Write,
            };
            Job {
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
                task,
            }
        }

        fn run(&self, command: &str) -> Task {
            Task::Run {
                command: command.into(),
                start: self.root.join("work"),
                user: "me".into(),
                language: "C.UTF-8".into(),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.other.kill();
            let _ = self.other.wait();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// All reports of one inner process, and what it printed.
    fn reports(program: &Program, job: &Job) -> (Vec<Value>, String) {
        let (mut child, mut channel) = program
            .start_inner(job, Stdio::piped(), Stdio::inherit())
            .unwrap();
        let mut all = Vec::new();
        while let Some(report) = receive(&mut channel).unwrap() {
            all.push(report);
        }
        let mut printed = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut printed)
            .unwrap();
        child.wait().unwrap();
        (all, printed)
    }

    #[test]
    fn all_rules_pass_the_check() {
        let f = Fixture::new();
        let (reports, _) = reports(&program(None), &f.job(Task::Check));
        assert_eq!(reports, [json!("ready")]);
    }

    /// AC10: with one rule less, the run ends with the name of its check, and the command has not
    /// run.
    #[test]
    fn each_missing_rule_is_named() {
        // All are tried before the test fails, so that one run on a new kernel names every problem.
        let mut problems = Vec::new();
        for (missing, name) in [
            (Missing::Files, "hub-files"),
            (Missing::Processes, "processes"),
            (Missing::Sockets, "sockets"),
            (Missing::Kill, "signals"),
            (Missing::FcntlOwner, "owner-fcntl"),
            (Missing::IoctlOwner, "owner-ioctl"),
            (Missing::PriorityByNumber, "priority"),
            (Missing::SocketpairType, "socketpair"),
            (Missing::Futex, "futex"),
            (Missing::Watching, "watching"),
            (Missing::SharedIo, "shared-io"),
            (Missing::OpenFlags, "open-flags"),
            (Missing::Marker, "marker"),
            (Missing::CrashLimit, "crash-limit"),
            (Missing::LowHalf, "high-bits"),
            (Missing::UnknownNumbers, "unknown-calls"),
        ] {
            let f = Fixture::new();
            let job = f.job(f.run("touch ran"));
            let (reports, _) = reports(&program(Some(missing)), &job);
            let is_named = reports.len() == 1 && reports[0]["failed"] == name;
            if !is_named || f.root.join("work/ran").exists() {
                problems.push(format!("{missing:?}: {reports:?} instead of {name}"));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Landlock 6 answers a signal to the hub as the filter does, and so does process 1 of another
    /// user on every kernel. The check must not take that for the rule of the filter.
    #[test]
    fn missing_signal_rule_is_named_when_the_targets_are_protected_by_something_else() {
        let f = Fixture::new();
        let mut job = f.job(Task::Check);
        job.targets.hub = 1;
        job.targets.supervisor = 1;
        let (with_the_rule, _) = reports(&program(None), &job);
        let (without, _) = reports(&program(Some(Missing::Kill)), &job);
        assert_eq!(with_the_rule, [json!("ready")]);
        assert_eq!(without[0]["failed"], "signals", "{without:?}");
    }

    /// AC10: the checks of the priority change nothing when their rule is missing. In a process
    /// namespace of its own, so that a mistake here cannot reach other processes of the user.
    #[test]
    fn priority_check_changes_nothing_when_the_rule_is_missing() {
        let test = "host_run::inner::tests::child_in_a_namespace";
        let out = Command::new("unshare")
            .args([
                "--user",
                "--map-current-user",
                "--pid",
                "--fork",
                "--mount-proc",
            ])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("HOST_TEST_NAMESPACE", "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        if text.contains("unshare failed") || text.contains("unshare: ") {
            assert!(std::env::var_os("HOST_CONTRACT").is_none(), "{text}");
            return;
        }
        assert!(text.contains("the priority stayed"), "{text}");
    }

    #[test]
    fn child_in_a_namespace() {
        if std::env::var_os("HOST_TEST_NAMESPACE").is_none() {
            return;
        }
        assert!(std::process::id() < 10, "a namespace of its own");
        let f = Fixture::new();
        let of_other = || {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", f.other.id())).unwrap();
            let after_name = stat.rsplit_once(')').unwrap().1.to_owned();
            let fields: Vec<&str> = after_name.split_whitespace().collect();
            let disk = Command::new("ionice")
                .args(["-p", &f.other.id().to_string()])
                .output();
            (fields[15..17].join(" "), disk.unwrap().stdout)
        };
        let before = of_other();
        for (missing, name) in [
            (Missing::PriorityOfUser, "priority-of-user"),
            (Missing::PriorityByNumber, "priority"),
            // Without any filter of ours, only the guard answers.
            (Missing::Filter, "priority-of-user"),
        ] {
            let (reports, _) = reports(&program(Some(missing)), &f.job(Task::Check));
            assert_eq!(reports[0]["failed"], name, "{missing:?}: {reports:?}");
            assert_eq!(of_other(), before, "{missing:?}");
        }
        println!("the priority stayed");
    }

    #[test]
    fn extra_descriptor_is_refused() {
        let f = Fixture::new();
        // The shell opens it without close-on-exec, as a careless hub would.
        let script = "exec 7<\"$TOKEN\"; exec \"$0\" \"$@\"";
        let inner = program(None);
        let mut args = vec![
            "-c".into(),
            script.into(),
            inner.path.clone().into_os_string(),
        ];
        args.extend(inner.args.clone());
        let mut env = inner.env.clone();
        env.push(("TOKEN".into(), f.root.join("home/token").into()));
        let leaking = Program {
            path: "/bin/bash".into(),
            args,
            env,
        };
        let (reports, _) = reports(&leaking, &f.job(f.run("cat <&7")));
        assert_eq!(reports[0]["failed"], "descriptors", "{reports:?}");
        assert!(reports[0]["why"].as_str().unwrap().contains("home/token"));
    }

    #[test]
    fn command_runs_with_a_new_environment_and_without_the_channel() {
        let f = Fixture::new();
        let job = f.job(f.run("env | sort; pwd; ls -l /dev/null >/dev/null; cat; echo end"));
        let (reports, printed) = reports(&program(None), &job);
        assert_eq!(reports, [json!("ready")]);
        let work = f.root.join("work");
        let work = work.display();
        for line in [
            format!("HOME={work}"),
            format!("TMPDIR={work}/.tmp"),
            "TERM=dumb".into(),
            "USER=me".into(),
            "GIT_CONFIG_NOSYSTEM=1".into(),
            format!("{work}"),
            "end".into(),
        ] {
            assert!(printed.lines().any(|l| l == line), "{line}: {printed}");
        }
        assert!(!printed.contains("HOST_TEST"), "{printed}");
    }

    /// The start folder is entered with the rules of the command.
    #[test]
    fn start_folder_outside_the_list_fails() {
        let f = Fixture::new();
        let mut job = f.job(f.run("true"));
        if let Task::Run { start, .. } = &mut job.task {
            *start = f.root.join("home/none");
        }
        let (reports, _) = reports(&program(None), &job);
        assert_eq!(reports[0]["failed"], "start-folder", "{reports:?}");
    }

    /// AC11: a folder that is another one than the hub checked ends the run.
    #[test]
    fn replaced_folder_is_refused() {
        let f = Fixture::new();
        let job = f.job(Task::Check);
        std::fs::rename(f.root.join("work"), f.root.join("old")).unwrap();
        std::fs::create_dir(f.root.join("work")).unwrap();
        let (reports, _) = reports(&program(None), &job);
        assert_eq!(reports[0]["failed"], "landlock", "{reports:?}");
        assert!(reports[0]["why"].as_str().unwrap().contains("replaced"));
    }

    #[test]
    fn job_that_cannot_be_read_is_refused() {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        let inner = program(None);
        let mut child = Command::new(&inner.path)
            .args(&inner.args)
            .envs(inner.env)
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(theirs)))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut ours, b"{}\n").unwrap();
        let report = receive(&mut BufReader::new(ours)).unwrap().unwrap();
        assert_eq!(report["failed"], "job");
        child.wait().unwrap();
    }
}

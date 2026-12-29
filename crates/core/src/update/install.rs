//! An update after a person pressed the button: download, check, try out, replace. Nothing is
//! replaced before the new programs ran on a copy of the database, and any error before that
//! leaves the programs as they are. The caller then lets the new program take over the process.

use super::fetch;
use super::hold::Hold;
use super::journal::Replacement;
use super::kind::{Facts, InstallKind, PROGRAMS};
use super::source::ReleaseSource;
use super::{checked, News, Version};
use crate::ask::{refuse, Refused};
use crate::{db, util};
use rusqlite::Connection;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The folder of an update, beside the programs: a rename works only on one disk.
const WORK: &str = ".dtech-aidlc-update";
/// The home of the new programs while they are tried out, in the real home.
const TRY: &str = "update-try";
const BACKUPS: &str = "backups";
const KEPT_BACKUPS: usize = 2;
/// The first start of a large program can be slow on a busy machine.
const VERSION_LIMIT: Duration = Duration::from_secs(30);
const SELF_CHECK_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Download,
    Check,
    Try,
    Replace,
    Restart,
}

impl Step {
    pub const COUNT: usize = 5;

    /// From 1 to [`Step::COUNT`].
    pub fn number(self) -> usize {
        self as usize + 1
    }

    pub fn label(self) -> &'static str {
        match self {
            Step::Download => "downloading",
            Step::Check => "checking the download",
            Step::Try => "trying the new version",
            Step::Replace => "replacing the programs",
            Step::Restart => "restarting",
        }
    }
}

/// The last update that this process was asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    At(Version, Step),
    /// The programs are as before; why, as a sentence.
    Failed(Version, String),
}

/// Updates the programs of this process.
pub struct Updater {
    pub home: PathBuf,
    pub facts: Facts,
    pub running: Version,
    pub source: Arc<dyn ReleaseSource>,
    progress: Mutex<Option<Progress>>,
}

impl Updater {
    pub fn new(
        home: PathBuf,
        facts: Facts,
        running: Version,
        source: Arc<dyn ReleaseSource>,
    ) -> Self {
        Updater {
            home,
            facts,
            running,
            source,
            progress: Mutex::default(),
        }
    }

    pub fn progress(&self) -> Option<Progress> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Progress>> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enter(&self, now: Progress) {
        *self.lock() = Some(now);
    }

    /// Refuses, or holds new work and gives back the update, which has not begun. `version` is
    /// the one on the button that the person pressed.
    pub fn begin(self: &Arc<Self>, version: &str, now_ms: i64) -> Result<Update, Refused> {
        let folder = match self.facts.kind() {
            InstallKind::Direct { folder } => folder,
            InstallKind::Docker => {
                let message = "This hub runs in Docker. Update it on the Docker host.";
                return Err(refuse(409, "not_here", message));
            }
            InstallKind::Other { reason } => return Err(refuse(409, "not_here", reason)),
        };
        let checked = checked(&self.home).map_err(|e| refuse(500, "update_failed", e))?;
        let news = checked.news(self.running, |v| self.facts.archive(v));
        let offered = match news {
            News::Available(offered) if offered.to_string() == version => offered,
            _ => {
                let message = "This version is not offered any more. Press Check now.";
                return Err(refuse(409, "changed", message));
            }
        };
        let archive = self
            .facts
            .archive(offered)
            .ok_or_else(|| refuse(409, "not_here", "No install file fits this system."))?;
        let hold = Hold::take(&self.home, now_ms)?;
        self.enter(Progress::At(offered, Step::Download));
        Ok(Update {
            updater: Arc::clone(self),
            version: offered,
            folder,
            archive,
            hold,
        })
    }
}

/// An update that may begin: it holds new work until it ends.
pub struct Update {
    updater: Arc<Updater>,
    version: Version,
    folder: PathBuf,
    archive: String,
    hold: Hold,
}

impl Update {
    /// Installs the version. When the new programs are in place it gives back the hold: the
    /// caller keeps it, stops the server and becomes the new program, which removes it. When
    /// `None`, all is as before.
    pub fn run(mut self) -> Option<Hold> {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.install()));
        match caught.unwrap_or_else(|_| Err("The update ended with a bug.".into())) {
            Ok(()) => {
                self.hold.hand_over();
                Some(self.hold)
            }
            Err(why) => {
                eprintln!("update: {why}");
                self.updater.enter(Progress::Failed(self.version, why));
                None
            }
        }
    }

    fn at(&self, step: Step) {
        self.updater.enter(Progress::At(self.version, step));
    }

    fn install(&self) -> Result<(), String> {
        let (home, version) = (&self.updater.home, self.version);
        let work = Folder::new(self.folder.join(WORK))?;
        let found = fetch::download(
            self.updater.source.as_ref(),
            version,
            &self.archive,
            &work.0,
        )?;
        self.at(Step::Check);
        let programs = Folder::new(work.0.join("programs"))?;
        found.unpack(&programs.0)?;
        self.at(Step::Try);
        try_out(home, &programs.0, version)?;
        self.at(Step::Replace);
        back_up(home, self.updater.running, util::now_ms())?;
        // The download may have taken longer than the hold.
        self.hold.look(util::now_ms()).map_err(|r| r.message)?;
        Replacement::new(
            home,
            &programs.0,
            &self.folder,
            self.updater.running,
            version,
        )
        .run()?;
        self.at(Step::Restart);
        Ok(())
    }
}

/// A new folder that only this user can open, deleted at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> Result<Folder, String> {
        // An update that was killed left it.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| format!("Cannot create {}: {e}.", path.display()))?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the new programs: each must have the right version, and the web app must open a copy of
/// the database and serve a page. They do not learn of the real home or its hubs.
fn try_out(home: &Path, programs: &Path, version: Version) -> Result<(), String> {
    let trial = Folder::new(home.join(TRY))?;
    for program in PROGRAMS {
        let said = run(
            &programs.join(program),
            "--version",
            &trial.0,
            VERSION_LIMIT,
        )?;
        if said != format!("{program} {version}\n") {
            return Err(format!(
                "The new {program} is not version {version}: it says \"{}\".",
                said.trim()
            ));
        }
    }
    let copy = db::path(&trial.0);
    copy_database(home, &copy)?;
    // The hubs are the user's: a trial must not find them.
    Connection::open(&copy)
        .and_then(|c| c.execute_batch("DELETE FROM roots; DELETE FROM app;"))
        .map_err(|e| format!("The copy of the database cannot be changed: {e}."))?;
    let web = programs.join("dtech-aidlc-web");
    run(&web, "self-check", &trial.0, SELF_CHECK_LIMIT).map(drop)
}

/// Runs `program` in the home `home` and returns what it says. An error unless it ends well
/// within `limit`.
fn run(program: &Path, arg: &str, home: &Path, limit: Duration) -> Result<String, String> {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let what = format!("The new {name} does not run ({arg})");
    let begin = Instant::now();
    let mut child = loop {
        let started = Command::new(program)
            .arg(arg)
            .env_clear()
            .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
            .env("HOME", home)
            .env("DTECH_AIDLC_HOME", home)
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn();
        match started {
            Ok(child) => break child,
            // Another thread starts a process right now, which still has the file open.
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && begin.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{what}: {e}.")),
        }
    };
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if begin.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => break None,
        }
    };
    // Also what it started.
    util::signal_group(child.id(), util::SIGKILL);
    let output = child
        .wait_with_output()
        .map_err(|e| format!("{what}: {e}."))?;
    match ended {
        Some(status) if status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Some(status) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr.lines().rfind(|l| !l.trim().is_empty());
            Err(format!(
                "{what}: {}.",
                last.map_or(status.to_string(), str::to_owned)
            ))
        }
        None => Err(format!(
            "{what}: it took longer than {} s.",
            limit.as_secs()
        )),
    }
}

/// Writes a complete copy of the machine database to the new file `to`, which only this user can
/// read.
fn copy_database(home: &Path, to: &Path) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("The database cannot be copied: {e}.");
    // SQLite fills an empty file, and keeps its mode.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(|e| fail(&e))?;
    let path = to.to_str().ok_or_else(|| fail(&"its path is not UTF-8"))?;
    db::open(home)?
        .execute("VACUUM INTO ?1", [path])
        .map_err(|e| fail(&e))?;
    file.sync_all().map_err(|e| fail(&e))
}

/// Keeps a copy of the database of the version `running`, and the one before it.
fn back_up(home: &Path, running: Version, now_ms: i64) -> Result<(), String> {
    let folder = home.join(BACKUPS);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .map_err(|e| format!("Cannot create {}: {e}.", folder.display()))?;
    copy_database(home, &folder.join(format!("{now_ms}-{running}.db")))?;
    let mut all: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map_err(|e| format!("Cannot read {}: {e}.", folder.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| made_at(path).is_some())
        .collect();
    all.sort_by_key(|path| std::cmp::Reverse(made_at(path)));
    for old in all.iter().skip(KEPT_BACKUPS) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// When a copy was made, from its name; `None` for a file that is not one of ours.
fn made_at(path: &Path) -> Option<i64> {
    let name = path.file_name()?.to_str()?.strip_suffix(".db")?;
    let (at, version) = name.split_once('-')?;
    Version::parse(version)?;
    at.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::source::Release;
    use crate::update::tests::{home, version};
    use crate::update::{check, SUMS};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A new `dtech-aidlc-web` whose self-check wants a database without hubs in its own home.
    const GOOD_WEB: &str = "#!/bin/sh
case $1 in
  --version) echo dtech-aidlc-web 2.44.0 ;;
  self-check) [ -s \"$DTECH_AIDLC_HOME/dtech-aidlc.db\" ] && [ \"$HOME\" = \"$DTECH_AIDLC_HOME\" ] ;;
  *) exit 9 ;;
esac
";

    /// The release 2.44.0 with small programs, and how often a file of it was asked for.
    struct Source {
        dir: PathBuf,
        asked: AtomicUsize,
    }

    impl ReleaseSource for Source {
        fn latest(&self) -> Result<Release, String> {
            Ok(Release {
                version: version("2.44.0"),
                files: vec![SUMS.into(), archive_name()],
            })
        }

        fn download(&self, _: Version, file: &str, to: &Path, _: u64) -> Result<(), String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let copied = std::fs::copy(self.dir.join(file), to);
            copied.map(drop).map_err(|e| e.to_string())
        }
    }

    fn archive_name() -> String {
        "dtech-aidlc-2.44.0-x86_64-unknown-linux-musl.tar.gz".into()
    }

    struct Machine {
        folder: PathBuf,
        source: Arc<Source>,
        updater: Arc<Updater>,
    }

    /// A hub of version 2.43.0 that has checked. `web`: the new web app.
    fn machine(name: &str, web: &str) -> Machine {
        let dir = home(name).canonicalize().unwrap();
        let (home, folder, release) = (dir.join("home"), dir.join("bin"), dir.join("release"));
        for made in [&folder, &release] {
            std::fs::create_dir_all(made).unwrap();
        }
        for program in PROGRAMS {
            std::fs::write(folder.join(program), format!("old {program}")).unwrap();
            let new = format!("#!/bin/sh\n[ \"$1\" = --version ] && echo {program} 2.44.0\n");
            std::fs::write(release.join(program), new).unwrap();
        }
        std::fs::write(release.join("dtech-aidlc-web"), web).unwrap();
        std::fs::write(release.join("LICENSE"), "MIT").unwrap();
        let archive = archive_name();
        let packed = Command::new("sh")
            .arg("-ec")
            .arg(format!("chmod 755 dtech-aidlc*; tar -czf {archive} dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp LICENSE; (sha256sum {archive} 2>/dev/null || shasum -a 256 {archive}) > SHA256SUMS"))
            .current_dir(&release)
            .status();
        assert!(packed.unwrap().success());
        let source = Arc::new(Source {
            dir: release,
            asked: AtomicUsize::new(0),
        });
        let facts = Facts {
            install: None,
            has_dockerenv: false,
            os: "linux",
            arch: "x86_64",
            program: folder.join("dtech-aidlc-web"),
        };
        check(&home, source.as_ref(), 1).unwrap();
        let updater = Updater::new(home, facts, version("2.43.0"), source.clone());
        Machine {
            folder,
            source,
            updater: Arc::new(updater),
        }
    }

    impl Machine {
        fn begin(&self) -> Result<Update, Refused> {
            self.updater.begin("2.44.0", util::now_ms())
        }

        /// The programs are byte for byte the old ones, and nothing is left beside them.
        fn assert_unchanged(&self) {
            assert_eq!(std::fs::read_dir(&self.folder).unwrap().count(), 3);
            for program in PROGRAMS {
                let text = std::fs::read_to_string(self.folder.join(program)).unwrap();
                assert_eq!(text, format!("old {program}"));
            }
            assert!(!self.updater.home.join(TRY).exists());
            let c = db::open(&self.updater.home).unwrap();
            assert!(!super::super::hold::is_held(&c, util::now_ms()).unwrap());
        }

        fn failure(&self) -> String {
            assert!(self.begin().unwrap().run().is_none());
            self.assert_unchanged();
            match self.updater.progress() {
                Some(Progress::Failed(v, why)) if v == version("2.44.0") => why,
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn update_replaces_the_programs_and_keeps_the_hold() {
        let m = machine("install", GOOD_WEB);
        drop(m.begin().unwrap().run().unwrap());

        assert_eq!(
            m.updater.progress(),
            Some(Progress::At(version("2.44.0"), Step::Restart))
        );
        let web = m.folder.join("dtech-aidlc-web");
        assert_eq!(std::fs::read_to_string(web).unwrap(), GOOD_WEB);
        assert!(!m.folder.join(WORK).exists());
        let c = db::open(&m.updater.home).unwrap();
        assert!(super::super::hold::is_held(&c, util::now_ms()).unwrap());
        let backups = std::fs::read_dir(m.updater.home.join(BACKUPS)).unwrap();
        assert_eq!(backups.count(), 1);
    }

    #[test]
    fn update_that_fails_the_try_out_changes_nothing() {
        let wrong_version = GOOD_WEB.replace("2.44.0", "2.44.1");
        let no_check =
            GOOD_WEB.replace("self-check)", "self-check) echo no page >&2; exit 1 ;; x)");
        for (name, web, why) in [
            ("wrong", wrong_version.as_str(), "is not version 2.44.0"),
            ("no-check", no_check.as_str(), "no page"),
            ("no-program", "\u{7f}not a program", "does not run"),
        ] {
            let m = machine(name, web);
            let reason = m.failure();
            assert!(reason.contains(why), "{name}: {reason}");
        }
    }

    #[test]
    fn update_with_a_damaged_download_changes_nothing() {
        let m = machine("damaged", GOOD_WEB);
        let archive = m.source.dir.join(archive_name());
        let mut bytes = std::fs::read(&archive).unwrap();
        bytes[100] ^= 1;
        std::fs::write(&archive, &bytes).unwrap();
        assert!(m.failure().contains("checksum"));

        // The next press tries again.
        bytes[100] ^= 1;
        std::fs::write(&archive, &bytes).unwrap();
        drop(m.begin().unwrap().run().unwrap());
    }

    #[test]
    fn update_that_is_refused_downloads_nothing() {
        let m = machine("refused", GOOD_WEB);
        let other = m.updater.begin("2.45.0", util::now_ms()).err().unwrap();
        assert_eq!((other.status, other.code), (409, "changed"));

        let first = m.begin().unwrap();
        let second = m.begin().err().unwrap();
        assert_eq!((second.status, second.code), (409, "update_running"));
        drop(first);

        std::fs::write(m.folder.join(".cargo-lock"), "").unwrap();
        let build = m.begin().err().unwrap();
        assert_eq!((build.status, build.code), (409, "not_here"));
        std::fs::remove_file(m.folder.join(".cargo-lock")).unwrap();

        assert_eq!(m.source.asked.load(Ordering::SeqCst), 0);
        m.assert_unchanged();
    }

    /// Work that an older program started during the download, because it does not know the hold.
    #[test]
    fn update_looks_for_work_again_before_it_replaces() {
        let writes_a_reply = GOOD_WEB.replace(
            "self-check)",
            "self-check) touch \"$DTECH_AIDLC_HOME/../tried\"; while [ ! -e \"$DTECH_AIDLC_HOME/../go\" ]; do sleep 0.02; done;",
        );
        let m = machine("second-look", &writes_a_reply);
        let home = m.updater.home.clone();
        let update = m.begin().unwrap();
        let running = std::thread::spawn(move || update.run());
        let begin = Instant::now();
        while !home.join("tried").exists() {
            assert!(begin.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(10));
        }
        db::open(&home)
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO roots(path, name, hub) VALUES('/x', 'x', 1);
                 INSERT INTO assistant_messages(hub, chat, role, state, text, at_ms)
                 VALUES('/x', 'c', 'assistant', 'writing', '', {});",
                util::now_ms()
            ))
            .unwrap();
        std::fs::write(home.join("go"), "").unwrap();

        assert!(running.join().unwrap().is_none());

        m.assert_unchanged();
        let progress = m.updater.progress();
        assert!(matches!(progress, Some(Progress::Failed(_, why)) if why.contains("reply")));
    }

    #[test]
    fn trial_gets_the_data_but_no_hubs() {
        let lists = GOOD_WEB.replace(
            "self-check)",
            "self-check) cp \"$DTECH_AIDLC_HOME/dtech-aidlc.db\" \"$DTECH_AIDLC_HOME/../seen.db\";",
        );
        let m = machine("trial", &lists);
        let home = &m.updater.home;
        db::open(home)
            .unwrap()
            .execute_batch(
                "INSERT INTO roots(path, name, hub) VALUES('/x', 'x', 1);
                 INSERT INTO tasks(hub, id, json) VALUES('/x', 't', '{}');",
            )
            .unwrap();

        drop(m.begin().unwrap().run().unwrap());

        let seen = Connection::open(home.join("seen.db")).unwrap();
        let count = |sql: &str| seen.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM roots"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM tasks"), 1);
        assert_eq!(count("PRAGMA user_version"), {
            let c = db::open(home).unwrap();
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        });
    }

    #[test]
    fn run_ends_a_program_that_hangs() {
        let dir = home("hangs");
        let program = dir.join("dtech-aidlc-web");
        util::write_script(&program, "#!/bin/sh\nsleep 60 & sleep 60\n");
        let begin = Instant::now();
        let why = run(&program, "self-check", &dir, Duration::from_millis(300)).unwrap_err();
        assert!(why.contains("took longer"), "{why}");
        assert!(begin.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn back_up_keeps_two_private_copies() {
        let home = home("backup");
        db::open(&home).unwrap();
        std::fs::create_dir_all(home.join(BACKUPS)).unwrap();
        std::fs::write(home.join(BACKUPS).join("mine.db"), "a person's file").unwrap();
        for at in [900, 1_000, 2_000] {
            back_up(&home, version("2.43.0"), at).unwrap();
        }
        let mut names: Vec<_> = std::fs::read_dir(home.join(BACKUPS))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["1000-2.43.0.db", "2000-2.43.0.db", "mine.db"]);
        let copy = std::fs::metadata(home.join(BACKUPS).join(&names[1])).unwrap();
        assert_eq!(copy.permissions().mode() & 0o777, 0o600);
    }
}

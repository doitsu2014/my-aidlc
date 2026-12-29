//! Replaces the three programs so that it can end anywhere. A journal file in the home says how
//! far it came, and the next start puts the old programs back unless the new version has served.
//!
//! Each program always exists under its name: the old one gets a second name,
//! `<name>.previous`, before the new one is renamed over it. `dtech-aidlc-web` is last, so the
//! program that a service starts is the old one, or a new one that reads this journal too.

use super::hold::{self, Lock};
use super::kind::PROGRAMS;
use super::Version;
use crate::{db, util};
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const FILE: &str = "update.json";

/// How far an update came.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The programs are being replaced: some may be old, some new.
    Replacing,
    /// All are new, and the new version has not started.
    Replaced,
    /// The new version has started and does not serve yet.
    Starting,
    Done,
    /// The old programs are back; why, as a sentence for the page.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    pub from: Version,
    pub to: Version,
    /// The folder of the programs.
    pub folder: PathBuf,
    pub state: State,
    pub at_ms: i64,
}

impl Journal {
    /// The journal of the last update; an unreadable one counts as none.
    pub fn read(home: &Path) -> Option<Journal> {
        let text = std::fs::read_to_string(home.join(FILE)).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let version = |key: &str| Version::parse(v[key].as_str()?);
        let state = match v["state"].as_str()? {
            "replacing" => State::Replacing,
            "replaced" => State::Replaced,
            "starting" => State::Starting,
            "done" => State::Done,
            "failed" => State::Failed(v["reason"].as_str().unwrap_or_default().to_owned()),
            _ => return None,
        };
        Some(Journal {
            from: version("from")?,
            to: version("to")?,
            folder: v["folder"].as_str()?.into(),
            state,
            at_ms: v["at_ms"].as_i64()?,
        })
    }

    /// Stores `state` so that it is on the disk before anything else happens.
    fn enter(&mut self, home: &Path, state: State) -> Result<(), String> {
        self.state = state;
        self.at_ms = util::now_ms();
        let (state, reason) = match &self.state {
            State::Replacing => ("replacing", None),
            State::Replaced => ("replaced", None),
            State::Starting => ("starting", None),
            State::Done => ("done", None),
            State::Failed(why) => ("failed", Some(why)),
        };
        let folder = self.folder.to_str().ok_or("the folder is not UTF-8")?;
        let text = json!({"from": self.from.to_string(), "to": self.to.to_string(),
            "folder": folder, "state": state, "reason": reason, "at_ms": self.at_ms});
        let write = || {
            let new = home.join("update.json.new");
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&new)?;
            file.write_all(text.to_string().as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&new, home.join(FILE))?;
            sync_folder(home)
        };
        write().map_err(|e: std::io::Error| format!("cannot write the update journal: {e}"))
    }

    fn is_open(&self) -> bool {
        !matches!(self.state, State::Done | State::Failed(_))
    }
}

/// A rename survives a power loss only after its folder is synced.
fn sync_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::File::open(folder)?.sync_all()
}

fn previous(program: &Path) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(".previous");
    name.into()
}

/// One step of the replacement. A kill can come between any two.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Removes what the update before this one kept, so that a `.previous` file always belongs
    /// to this update.
    Clean,
    Enter,
    Keep(&'static str),
    Put(&'static str),
    Finish,
}

fn steps() -> Vec<Step> {
    let mut all = vec![Step::Clean, Step::Enter];
    for program in PROGRAMS {
        all.extend([Step::Keep(program), Step::Put(program)]);
    }
    all.push(Step::Finish);
    all
}

/// A replacement of the programs in `journal.folder` by those in `new`, on the same disk.
pub struct Replacement {
    home: PathBuf,
    new: PathBuf,
    journal: Journal,
}

impl Replacement {
    pub fn new(home: &Path, new: &Path, folder: &Path, from: Version, to: Version) -> Self {
        Replacement {
            home: home.to_owned(),
            new: new.to_owned(),
            journal: Journal {
                from,
                to,
                folder: folder.to_owned(),
                state: State::Replacing,
                at_ms: 0,
            },
        }
    }

    /// Replaces all three programs, or none.
    pub fn run(mut self) -> Result<(), String> {
        for step in steps() {
            let Err(e) = self.take(step) else { continue };
            let why = format!("The programs could not be replaced: {e}.");
            return Err(match undo(&self.home, &mut self.journal, &why) {
                Ok(()) => why,
                Err(undo) => format!("{why} {undo}"),
            });
        }
        Ok(())
    }

    fn take(&mut self, step: Step) -> Result<(), String> {
        let folder = &self.journal.folder;
        let done = match step {
            Step::Clean => PROGRAMS
                .iter()
                .try_for_each(|p| remove_if_there(&previous(&folder.join(p))))
                .and_then(|()| sync_folder(folder)),
            Step::Enter => return self.journal.enter(&self.home, State::Replacing),
            Step::Keep(program) => keep(&folder.join(program)),
            Step::Put(program) => std::fs::rename(self.new.join(program), folder.join(program)),
            Step::Finish => {
                sync_folder(folder).map_err(|e| e.to_string())?;
                return self.journal.enter(&self.home, State::Replaced);
            }
        };
        done.map_err(|e| e.to_string())
    }
}

fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Gives `program` its second name; a copy where the disk has no hard links.
fn keep(program: &Path) -> std::io::Result<()> {
    let previous = previous(program);
    if std::fs::hard_link(program, &previous).is_ok() {
        return Ok(());
    }
    // Under another name first: half a copy must never be put back.
    let mut half = previous.as_os_str().to_owned();
    half.push(".new");
    std::fs::copy(program, &half)?;
    std::fs::File::open(&half)?.sync_all()?;
    std::fs::rename(&half, &previous)
}

/// Puts the old programs back and records why. Can be repeated after it was cut off.
fn undo(home: &Path, journal: &mut Journal, why: &str) -> Result<(), String> {
    let put_back = || {
        for program in PROGRAMS {
            let program = journal.folder.join(program);
            let previous = previous(&program);
            if std::fs::symlink_metadata(&previous).is_ok() {
                std::fs::rename(&previous, &program)?;
                // Both names of one file: the rename did nothing.
                remove_if_there(&previous)?;
            }
        }
        sync_folder(&journal.folder)
    };
    put_back().map_err(|e: std::io::Error| {
        format!(
            "The old programs could not be put back ({e}): rename the files .previous in {} by hand.",
            journal.folder.display()
        )
    })?;
    journal.enter(home, State::Failed(why.to_owned()))
}

/// What `dtech-aidlc-web` does first when it starts.
pub enum AtStart {
    Serve,
    /// This is the first start of a new version: it must show that it serves.
    Prove(Trial),
    /// The old programs are back: become this one.
    Become(PathBuf),
}

/// Reads the journal before anything else happens. `program`: the running program, without links.
pub fn at_start(home: &Path, program: &Path, running: Version) -> AtStart {
    if !home.is_dir() {
        return AtStart::Serve;
    }
    // Another process updates or proves itself right now, and this one is not part of it.
    let Some(lock) = wait_for_lock(home) else {
        return AtStart::Serve;
    };
    let mut journal = match Journal::read(home) {
        Some(j) if j.is_open() => j,
        _ => {
            // Nobody updates, so a hold was left by a process that died.
            release(home);
            return AtStart::Serve;
        }
    };
    if program.parent() != Some(&journal.folder) {
        // A copy of the program somewhere else; the journal is not about it.
        return AtStart::Serve;
    }
    let is_new = running == journal.to;
    let why = match journal.state {
        State::Replaced if is_new => match journal.enter(home, State::Starting) {
            Ok(()) => {
                return AtStart::Prove(Trial {
                    home: home.to_owned(),
                    program: program.to_owned(),
                    journal,
                    is_proven: AtomicBool::new(false),
                    _lock: lock,
                })
            }
            Err(e) => format!("The new version could not start: {e}."),
        },
        State::Starting => "The new version ended before it answered.".to_owned(),
        _ => "The hub was stopped while its programs were replaced.".to_owned(),
    };
    if let Err(e) = undo(home, &mut journal, &why) {
        // Becoming the program under this name would only come back here.
        eprintln!("update: {e}");
        return AtStart::Serve;
    }
    release(home);
    if is_new {
        AtStart::Become(program.to_owned())
    } else {
        AtStart::Serve
    }
}

/// The lock, also when a process that starts right now still has the open file of the program that
/// became this one.
fn wait_for_lock(home: &Path) -> Option<Lock> {
    for _ in 0..20 {
        if let Ok(lock) = Lock::take(home) {
            return Some(lock);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Removes the hold. When that fails it ends by itself.
fn release(home: &Path) {
    if db::path(home).exists() {
        if let Err(e) = hold::remove(home) {
            eprintln!("update: the hold stays for up to 15 minutes: {e}");
        }
    }
}

/// Puts the old programs back after the new one could not be started in place of this process.
pub fn not_started(home: &Path, why: &str) -> Result<(), String> {
    let mut journal = Journal::read(home).ok_or("The update journal cannot be read.")?;
    undo(home, &mut journal, why)?;
    release(home);
    Ok(())
}

/// The first start of a new version, until it serves. It keeps the lock of the update.
pub struct Trial {
    home: PathBuf,
    program: PathBuf,
    journal: Journal,
    is_proven: AtomicBool,
    _lock: Lock,
}

impl Trial {
    /// The new version serves: the update is complete, and work may start again.
    pub fn prove(&self) -> Result<(), String> {
        self.journal.clone().enter(&self.home, State::Done)?;
        self.is_proven.store(true, Ordering::SeqCst);
        release(&self.home);
        Ok(())
    }

    /// The new version ended with the error `why`. The old program to become, unless this one
    /// had served before.
    pub fn failed(&self, why: &str) -> Result<Option<PathBuf>, String> {
        if self.is_proven.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let why = format!("The new version did not start: {why}");
        undo(&self.home, &mut self.journal.clone(), &why)?;
        release(&self.home);
        Ok(Some(self.program.clone()))
    }

    /// A person or the system stopped it before it served, which is no failure: the next start
    /// tries again.
    pub fn stopped(&self) {
        if !self.is_proven.load(Ordering::SeqCst) {
            if let Err(e) = self.journal.clone().enter(&self.home, State::Replaced) {
                eprintln!("update: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::tests::{home, version};

    /// A home, the folder of the programs and the folder of the new ones.
    struct Machine {
        home: PathBuf,
        folder: PathBuf,
        new: PathBuf,
    }

    fn machine(name: &str) -> Machine {
        let dir = home(name).canonicalize().unwrap();
        let m = Machine {
            home: dir.join("home"),
            folder: dir.join("bin"),
            new: dir.join("bin/.new"),
        };
        std::fs::create_dir_all(&m.home).unwrap();
        std::fs::create_dir_all(&m.new).unwrap();
        for program in PROGRAMS {
            std::fs::write(m.folder.join(program), format!("old {program}")).unwrap();
            std::fs::write(m.new.join(program), format!("new {program}")).unwrap();
            // As an earlier update left it.
            let older = previous(&m.folder.join(program));
            std::fs::write(older, "older").unwrap();
        }
        m
    }

    const FROM: &str = "2.43.0";
    const TO: &str = "2.44.0";

    impl Machine {
        fn replacement(&self) -> Replacement {
            Replacement::new(
                &self.home,
                &self.new,
                &self.folder,
                version(FROM),
                version(TO),
            )
        }

        /// Which programs are there now: `old`, `new` or both.
        fn programs(&self) -> Vec<String> {
            let mut kinds: Vec<String> = PROGRAMS
                .iter()
                .map(|p| {
                    let text = std::fs::read_to_string(self.folder.join(p)).unwrap();
                    let (kind, name) = text.split_once(' ').unwrap();
                    assert_eq!(name, *p);
                    kind.to_owned()
                })
                .collect();
            kinds.dedup();
            kinds
        }

        /// The version that a service would start now.
        fn version_on_disk(&self) -> Version {
            let web = std::fs::read_to_string(self.folder.join("dtech-aidlc-web")).unwrap();
            version(if web.starts_with("new") { TO } else { FROM })
        }

        fn start(&self) -> AtStart {
            let program = self.folder.join("dtech-aidlc-web");
            at_start(&self.home, &program, self.version_on_disk())
        }

        /// Starts until a program serves, as a service does; each start that is asked to prove
        /// itself dies before it serves. Returns the number of starts.
        fn start_until_it_serves(&self) -> usize {
            for starts in 1..5 {
                let mut now = self.start();
                // `Become` is an `exec` in the same start.
                if matches!(now, AtStart::Become(_)) {
                    now = self.start();
                }
                if matches!(now, AtStart::Serve) {
                    return starts;
                }
            }
            panic!("no version serves");
        }

        fn state(&self) -> State {
            Journal::read(&self.home).unwrap().state
        }

        fn is_held(&self) -> bool {
            hold::is_held(&db::open(&self.home).unwrap(), util::now_ms()).unwrap()
        }
    }

    #[test]
    fn replacement_keeps_the_old_programs() {
        let m = machine("replace");
        m.replacement().run().unwrap();
        assert_eq!(m.programs(), ["new"]);
        assert_eq!(m.state(), State::Replaced);
        for program in PROGRAMS {
            let kept = std::fs::read_to_string(previous(&m.folder.join(program))).unwrap();
            assert_eq!(kept, format!("old {program}"));
        }
    }

    #[test]
    fn kill_after_any_step_ends_with_the_old_programs() {
        for done in 0..=steps().len() {
            let m = machine(&format!("kill-{done}"));
            let mut replacement = m.replacement();
            for step in &steps()[..done] {
                replacement.take(*step).unwrap();
            }
            drop(replacement);

            let starts = m.start_until_it_serves();

            assert_eq!(m.programs(), ["old"], "after {done} steps");
            // All files were replaced only after the last step: the new version gets one start.
            let expected = if done == steps().len() { 2 } else { 1 };
            assert_eq!(starts, expected, "after {done} steps");
        }
    }

    /// A kill while the old programs are put back.
    #[test]
    fn kill_during_the_way_back_ends_with_the_old_programs() {
        for back in 0..=PROGRAMS.len() {
            let m = machine(&format!("back-{back}"));
            m.replacement().run().unwrap();
            assert!(matches!(m.start(), AtStart::Prove(_)));
            for program in &PROGRAMS[..back] {
                let program = m.folder.join(program);
                std::fs::rename(previous(&program), &program).unwrap();
            }

            assert_eq!(m.start_until_it_serves(), 1);

            assert_eq!(m.programs(), ["old"], "after {back} programs");
            assert!(matches!(m.state(), State::Failed(_)));
        }
    }

    #[test]
    fn replacement_that_fails_puts_all_back() {
        for missing in PROGRAMS {
            let m = machine(&format!("missing-{missing}"));
            std::fs::remove_file(m.new.join(missing)).unwrap();
            let why = m.replacement().run().unwrap_err();
            assert!(why.contains("could not be replaced"), "{why}");
            assert_eq!(m.programs(), ["old"]);
            assert_eq!(m.state(), State::Failed(why));
            assert!(matches!(m.start(), AtStart::Serve));
        }
    }

    #[test]
    fn new_version_that_serves_stays() {
        let m = machine("serves");
        let mut held = hold::Hold::take(&m.home, util::now_ms()).unwrap();
        m.replacement().run().unwrap();
        held.hand_over();
        drop(held);
        let AtStart::Prove(trial) = m.start() else {
            panic!("the first start is a trial")
        };
        assert_eq!(m.state(), State::Starting);
        assert!(m.is_held());
        // Another process starts meanwhile and must not undo the update.
        assert!(matches!(m.start(), AtStart::Serve));
        assert_eq!(m.programs(), ["new"]);

        trial.prove().unwrap();

        assert!(!m.is_held());
        assert_eq!(trial.failed("later").unwrap(), None);
        drop(trial);
        assert!(matches!(m.start(), AtStart::Serve));
        assert_eq!((m.programs(), m.state()), (vec!["new".into()], State::Done));
    }

    #[test]
    fn new_version_that_ends_with_an_error_goes_back_at_once() {
        let m = machine("error");
        let mut held = hold::Hold::take(&m.home, util::now_ms()).unwrap();
        m.replacement().run().unwrap();
        held.hand_over();
        drop(held);
        let AtStart::Prove(trial) = m.start() else {
            panic!("the first start is a trial")
        };

        let next = trial.failed("cannot bind").unwrap();

        assert_eq!(next, Some(m.folder.join("dtech-aidlc-web")));
        assert_eq!(m.programs(), ["old"]);
        assert!(matches!(m.state(), State::Failed(why) if why.contains("cannot bind")));
        assert!(!m.is_held());
    }

    #[test]
    fn new_version_that_a_person_stopped_gets_another_start() {
        let m = machine("stopped");
        m.replacement().run().unwrap();
        for _ in 0..2 {
            let AtStart::Prove(trial) = m.start() else {
                panic!("it tries again")
            };
            trial.stopped();
        }
        assert_eq!(m.programs(), ["new"]);
    }

    #[test]
    fn program_in_another_folder_leaves_the_update_alone() {
        let m = machine("elsewhere");
        m.replacement().run().unwrap();
        let other = m.home.join("dtech-aidlc-web");
        assert!(matches!(
            at_start(&m.home, &other, version(FROM)),
            AtStart::Serve
        ));
        assert_eq!(
            (m.programs(), m.state()),
            (vec!["new".into()], State::Replaced)
        );
    }

    #[test]
    fn program_that_cannot_become_the_new_one_goes_back() {
        let m = machine("no-exec");
        m.replacement().run().unwrap();
        not_started(&m.home, "Permission denied").unwrap();
        assert_eq!(m.programs(), ["old"]);
        assert!(matches!(m.start(), AtStart::Serve));
    }

    #[test]
    fn way_back_that_fails_serves_and_is_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let m = machine("stuck");
        m.replacement().run().unwrap();
        assert!(matches!(m.start(), AtStart::Prove(_)));
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&m.folder, mode).unwrap();
        };
        mode(0o500);
        let stuck = m.start();
        mode(0o700);
        assert!(matches!(stuck, AtStart::Serve));
        assert_eq!(m.programs(), ["new"]);

        assert_eq!(m.start_until_it_serves(), 1);
        assert_eq!(m.programs(), ["old"]);
    }

    #[test]
    fn hold_of_a_process_that_died_is_removed_at_the_next_start() {
        let m = machine("dead-hold");
        let mut held = hold::Hold::take(&m.home, util::now_ms()).unwrap();
        held.hand_over();
        drop(held);
        assert!(m.is_held());
        assert!(matches!(m.start(), AtStart::Serve));
        assert!(!m.is_held());
    }
}

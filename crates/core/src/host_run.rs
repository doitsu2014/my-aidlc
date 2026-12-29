//! One command of the Assistant on the hub's machine, after a person confirmed it. [`Host`] owns
//! the run: it decides whether it may start, writes it down before and after, and ends it. What a
//! system does for it is behind the port [`Processes`].

#[cfg(test)]
pub(crate) mod fake;
pub mod output;
mod record;

use crate::ask::{refuse, Refused};
use crate::host_control::{self, Folder, Places, Setting};
use crate::host_sandbox::{Checked, HostSandbox};
use crate::keychain::Keychain;
use crate::{assistant_tools, db, util};
use output::Output;
use record::{End, State};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The longest a command may take, in seconds, and what it gets when nobody says more.
pub const LONGEST_S: u64 = 1_800;
pub const USUAL_S: u64 = 120;
/// How often the output of a running command is stored.
const STORE_EVERY: Duration = Duration::from_millis(500);
/// How long the sandbox may take before the command starts.
const STARTING: Duration = Duration::from_secs(60);
/// The supervisor ends everything in 10 seconds or says what is left.
const ENDING: Duration = Duration::from_secs(15);
/// Longer than ending a command and emptying its temporary folder takes.
const SHUTDOWN: Duration = Duration::from_secs(25);
/// Only files up to this size are searched for secrets.
const SEARCHED_BYTES: u64 = 1024 * 1024;

/// What surrounds every start of the sandbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Around {
    /// The work folder first.
    pub folders: Vec<Checked>,
    /// The number by which the processes are found again.
    pub marker: u64,
    pub home: PathBuf,
    pub hub: PathBuf,
    /// The port of the hub.
    pub port: u16,
}

/// The confirmed command.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub command: String,
    pub start: PathBuf,
    pub user: String,
    pub language: String,
}

/// What a running command tells. Only the supervisor can write a frame: what the command prints
/// arrives as `Output`.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    /// All checks from the inside passed; the command starts now.
    Ready,
    /// Nothing ran, because of this check.
    Failed {
        check: String,
        why: String,
    },
    Output(Vec<u8>),
    /// The command ended; `left`: some of its processes could not be ended.
    Ended {
        exit: i32,
        left: bool,
    },
    /// The supervisor is gone without `Ended`.
    Lost,
}

/// A started command. Dropping it ends the command too.
pub trait Running: Send {
    /// The next frame; `None` when there is none within `wait`.
    fn next(&mut self, wait: Duration) -> Option<Frame>;
    /// Asks for the end of all processes; `Ended` follows.
    fn stop(&mut self);
}

/// What starts, ends and finds the processes of a command on one system.
pub trait Processes: HostSandbox {
    /// Opens a listed folder without following a link, and keeps who it is.
    fn open(&self, folder: Folder) -> Result<Checked, String>;
    /// Files and folders that every command can read and that can hold a secret by mistake.
    fn searched(&self) -> Vec<PathBuf>;
    /// A marker that no process has.
    fn marker(&self) -> Result<u64, String>;
    fn start(&self, around: &Around, order: &Order) -> Result<Box<dyn Running>, String>;
    /// Ends every process with the marker. Returns whether none is left.
    fn sweep(&self, marker: u64) -> bool;
    /// Empties the folder for temporary files, inside the sandbox.
    fn tidy(&self, around: &Around) -> Result<(), String>;
    /// All checks from the inside, and that detached processes are ended.
    fn check(&self, around: &Around) -> Result<(), String>;
}

/// A proposal as it was claimed.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub action: i64,
    pub chat: String,
    pub command: String,
    pub folder: PathBuf,
    pub limit_s: u64,
}

/// Why a run has to end before its command does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reason {
    Person,
    TurnedOff,
    HubStops,
}

type Stop = Arc<Mutex<Option<Reason>>>;

/// The host commands of one hub, one at a time on this machine.
pub struct Host {
    hub: PathBuf,
    home: PathBuf,
    /// The environment of the hub.
    env: Vec<(String, String)>,
    port: u16,
    processes: Box<dyn Processes>,
    slot: Arc<Slot>,
}

#[derive(Default)]
struct Slot {
    state: Mutex<Occupied>,
    freed: Condvar,
}

#[derive(Default)]
struct Occupied {
    /// The action and how to stop it; 0 for a check.
    open: Option<(i64, Stop)>,
    /// The server stops: nothing starts any more.
    closed: bool,
    /// Markers of processes that could not be ended.
    left: Vec<u64>,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, Occupied> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The place of the one action that runs. Frees it when it is dropped, also after a panic.
struct Place {
    slot: Arc<Slot>,
    stop: Stop,
    /// Other hubs of this machine wait for it. Freed by the system when the hub dies.
    _file: std::fs::File,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.slot.lock().open = None;
        self.slot.freed.notify_all();
    }
}

/// All that was decided before the start.
struct Prepared {
    around: Around,
    order: Order,
    secrets: Vec<String>,
}

fn unavailable(e: impl std::fmt::Display) -> Refused {
    refuse(500, "host_control_unavailable", e.to_string())
}

fn is_off() -> Refused {
    refuse(
        409,
        "host_control_off",
        "Host control is off. A person can turn it on in Settings.",
    )
}

/// Refused unless host control of `hub` is on.
pub(crate) fn require_on(c: &Connection, hub: &Path) -> Result<Setting, Refused> {
    let setting = host_control::load_in(c, hub)?;
    if !setting.on {
        return Err(is_off());
    }
    Ok(setting)
}

/// Where a command starts: a listed folder or one below it. Only the text is compared, because a
/// command could have changed what is there; the folder is entered inside the sandbox.
pub fn check_start(folder: &Path, folders: &[Folder]) -> Result<(), Refused> {
    use std::path::Component;
    let plain = folder
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if plain && folders.iter().any(|f| folder.starts_with(&f.path)) {
        return Ok(());
    }
    let list: Vec<_> = folders
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    Err(refuse(
        409,
        "folder_not_listed",
        format!(
            "{} is not one of the folders for commands: {}.",
            folder.display(),
            list.join(", ")
        ),
    ))
}

/// Refused when a file that every command can read holds a known secret; names the file.
fn no_secret_in(searched: &[PathBuf], secrets: &[String]) -> Result<(), Refused> {
    let mut open = searched.to_vec();
    while let Some(path) = open.pop() {
        // What the hub's user cannot read, a command cannot read either.
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let entries = std::fs::read_dir(&path).into_iter().flatten().flatten();
            open.extend(entries.map(|e| e.path()));
            continue;
        }
        // A link may lead to a file, but not to a folder: it could lead back here.
        let small = |m: &std::fs::Metadata| m.is_file() && m.len() <= SEARCHED_BYTES;
        if !std::fs::metadata(&path).is_ok_and(|m| small(&m)) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        if secrets.iter().any(|s| !s.is_empty() && text.contains(s)) {
            return Err(refuse(
                409,
                "secret_in_readable",
                format!(
                    "{} holds a secret of the hub, and every command can read it. Remove the \
                     secret from it first.",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

impl Host {
    pub fn new(
        hub: &Path,
        home: &Path,
        env: &[(String, String)],
        port: u16,
        processes: Box<dyn Processes>,
    ) -> Host {
        Host {
            hub: hub.to_owned(),
            home: home.to_owned(),
            env: env.to_vec(),
            port,
            processes,
            slot: Arc::default(),
        }
    }

    fn places(&self) -> Result<Places, Refused> {
        Places::of(&self.home, &self.env)
    }

    /// Ends what an earlier hub left behind: its processes first, then the entries. Until this
    /// returned, no command is accepted.
    pub fn recover(&self) -> Result<(), Refused> {
        // Another hub process of this machine may be running one: that one is not lost.
        let place = match self.take(0, true) {
            Ok(place) => place,
            Err(e) if e.code == "host_busy" => return Ok(()),
            Err(e) => return Err(e),
        };
        for (action, marker) in record::open_runs(&self.hub)? {
            let none_left = self.sweep(marker);
            let end = End::interrupted("hub_stopped", !none_left);
            record::finish(&self.hub, action, &end, None)?;
        }
        drop(place);
        record::forget_without_chat(&self.hub)
    }

    /// Ends every process with the marker and remembers it when one is left.
    fn sweep(&self, marker: u64) -> bool {
        let none_left = self.processes.sweep(marker);
        let left = &mut self.slot.lock().left;
        left.retain(|m| *m != marker);
        if !none_left {
            left.push(marker);
        }
        none_left
    }

    /// Takes the one place on this machine. `anyway`: also when processes of an earlier action
    /// are left.
    fn take(&self, action: i64, anyway: bool) -> Result<Place, Refused> {
        let busy = || {
            refuse(
                409,
                "host_busy",
                "Another host command is running. Wait for it or stop it.",
            )
        };
        let mut state = self.slot.lock();
        if state.closed {
            return Err(refuse(503, "stopping", "The hub is stopping."));
        }
        if state.open.is_some() {
            return Err(busy());
        }
        if !state.left.is_empty() && !anyway {
            return Err(refuse(
                503,
                "processes_left",
                "Processes of an earlier command could not be ended. Use \"Check protection\" in \
                 Settings to try again.",
            ));
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.home.join("host.lock"))
            .map_err(unavailable)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Err(busy()),
            Err(std::fs::TryLockError::Error(e)) => return Err(unavailable(e)),
        }
        let stop = Stop::default();
        state.open = Some((action, Arc::clone(&stop)));
        Ok(Place {
            slot: Arc::clone(&self.slot),
            stop,
            _file: file,
        })
    }

    /// Starts the proposal that `claim` takes, for the person `by`, and returns once its command
    /// runs. `claim` is asked twice: before anything is tried, and in the transaction that writes
    /// it down. When the command cannot start, the proposal has failed and nothing ran; when it is
    /// refused earlier, it stays open.
    pub fn start(
        self: &Arc<Self>,
        by: &str,
        claim: &dyn Fn(&Connection) -> Result<Request, Refused>,
    ) -> Result<(), Refused> {
        let mut c = db::open_default().map_err(unavailable)?;
        let (request, setting) = {
            let look = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(unavailable)?;
            // Dropped without a commit: nothing is claimed yet.
            (claim(&look)?, require_on(&look, &self.hub)?)
        };
        let place = self.take(request.action, false)?;
        let prepared = self.prepare(&request, &setting);
        let marker = prepared.as_ref().map_or(0, |p| p.around.marker);

        let tx = db::immediate(&mut c).map_err(unavailable)?;
        let changed = claim(&tx)? != request;
        if require_on(&tx, &self.hub)? != setting || changed {
            let message = "The folders or the command changed in this moment. Try again.";
            return Err(refuse(409, "changed", message));
        }
        record::begin(&tx, &self.hub, &request, by, marker)?;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(e) => {
                let end = End::not_started(e.code, &e.message);
                record::finish_in(&tx, &self.hub, request.action, &end, None)?;
                tx.commit().map_err(unavailable)?;
                return Err(e);
            }
        };
        tx.commit().map_err(unavailable)?;

        let (told, first) = mpsc::channel();
        let host = Arc::clone(self);
        let action = request.action;
        let thread = std::thread::Builder::new().name("host-command".into());
        let spawned = thread.spawn(move || host.run(&request, prepared, &place, &told));
        if let Err(e) = spawned {
            let end = End::not_started("thread", &e.to_string());
            record::finish(&self.hub, action, &end, None)?;
            return Err(unavailable(e));
        }
        // The thread always says it, except when it panics.
        first.recv().unwrap_or(Ok(()))
    }

    /// Everything that must hold before a command starts.
    fn prepare(&self, request: &Request, setting: &Setting) -> Result<Prepared, Refused> {
        host_control::check_command(&request.command)?;
        let mut around = self.around(setting)?;
        let folders = setting.all_folders(&self.places()?);
        check_start(&request.folder, &folders)?;
        let secrets = self.secrets()?;
        if secrets.iter().any(|s| request.command.contains(s)) {
            return Err(secret_in_command());
        }
        no_secret_in(&self.processes.searched(), &secrets)?;
        let marker = self.processes.marker();
        around.marker = marker.map_err(|e| refuse(409, "no_marker", e))?;
        self.processes.tidy(&around).map_err(|e| {
            let message = format!("The folder for temporary files could not be emptied: {e}");
            refuse(503, "tidy_failed", message)
        })?;
        let language = self.env.iter().find(|(k, v)| k == "LANG" && !v.is_empty());
        Ok(Prepared {
            around,
            order: Order {
                command: request.command.clone(),
                start: request.folder.clone(),
                user: user(),
                language: language.map_or("C.UTF-8".into(), |(_, v)| v.clone()),
            },
            secrets,
        })
    }

    /// The rules for the folders, looked at again and with the folders opened.
    fn around(&self, setting: &Setting) -> Result<Around, Refused> {
        let places = self.places()?;
        self.processes.available(&places)?;
        let folders = setting.all_folders(&places);
        host_control::check_overlaps(&folders)?;
        let open = |folder: Folder| {
            host_control::check_folder(&folder.path, folder.access, &places)?;
            self.processes
                .open(folder)
                .map_err(|e| refuse(409, "folder_changed", e))
        };
        Ok(Around {
            folders: folders.into_iter().map(open).collect::<Result<_, _>>()?,
            marker: 0,
            home: self.home.clone(),
            hub: self.hub.clone(),
            port: self.port,
        })
    }

    fn secrets(&self) -> Result<Vec<String>, Refused> {
        assistant_tools::known_secrets(&self.home, &Keychain::from_env(&self.env))
    }

    /// Refuses a command that holds a known secret: it would be stored and shown.
    pub fn check_no_secret(&self, command: &str) -> Result<(), Refused> {
        if self.secrets()?.iter().any(|s| command.contains(s)) {
            return Err(secret_in_command());
        }
        Ok(())
    }

    fn run(
        &self,
        request: &Request,
        prepared: Prepared,
        place: &Place,
        told: &Sender<Result<(), Refused>>,
    ) {
        let mut output = Output::new(prepared.secrets);
        let around = &prepared.around;
        let end = match self.processes.start(around, &prepared.order) {
            Ok(mut running) => {
                let limit = Duration::from_secs(request.limit_s);
                let mut follow = Follow {
                    stop: &place.stop,
                    limit,
                    told,
                    output: &mut output,
                    store: &|text, cut| record::store(&self.hub, request.action, text, cut),
                };
                follow.until_it_ends(running.as_mut())
            }
            Err(e) => End::not_started("supervisor", &e),
        };
        let end = if end.lost || end.left {
            End {
                left: !self.sweep(around.marker),
                ..end
            }
        } else {
            end
        };
        // The next command does it again and says so when it fails.
        if let Err(e) = self.processes.tidy(around) {
            eprintln!("host command: the temporary folder is not empty: {e}");
        }
        let kept = Some(output.finished());
        if let Err(e) = record::finish(&self.hub, request.action, &end, kept) {
            eprintln!(
                "host command: cannot write the end of proposal {}: {}",
                request.action, e.message
            );
        }
        if end.state == State::Failed {
            let _ = told.send(Err(refuse(503, "sandbox_failed", end.why)));
        }
    }

    /// Stops the action if it runs.
    pub fn stop(&self, action: i64) -> Result<(), Refused> {
        match &self.slot.lock().open {
            Some((open, stop)) if *open == action => {
                ask_to_stop(stop, Reason::Person);
                Ok(())
            }
            _ => Err(refuse(409, "not_running", "This command does not run.")),
        }
    }

    /// Whether the chat waits for the end of a command.
    pub fn is_running_in(&self, chat: &str) -> Result<bool, Refused> {
        record::is_running_in(&self.hub, chat)
    }

    /// Whether a command runs or a check is made.
    pub fn is_busy(&self) -> bool {
        self.slot.lock().open.is_some()
    }

    /// Ends the running command and starts no other one, for a server that stops.
    pub fn shutdown(&self) {
        let mut state = self.slot.lock();
        state.closed = true;
        if let Some((_, stop)) = &state.open {
            ask_to_stop(stop, Reason::HubStops);
        }
        let _ = self
            .slot
            .freed
            .wait_timeout_while(state, SHUTDOWN, |s| s.open.is_some());
    }

    /// `{id, state, exit, started_ms, seconds, output, cut, error, reason}` of an action.
    pub fn view(&self, action: i64) -> Result<Value, Refused> {
        record::view(&self.hub, action, util::now_ms())
    }

    /// The last `n` commands from the audit, the newest first.
    pub fn recent(&self, n: usize) -> Vec<Value> {
        record::recent(&self.hub, n)
    }

    /// All checks of the protection, with nothing of a person run. Ends processes that an earlier
    /// command left.
    pub fn check(&self) -> Result<(), Refused> {
        let setting = host_control::load(&self.hub)?;
        let _place = self.take(0, true)?;
        let mut around = self.around(&setting)?;
        let left = self.slot.lock().left.clone();
        // Every one of them is tried.
        if left.into_iter().filter(|m| !self.sweep(*m)).count() > 0 {
            return Err(refuse(
                503,
                "processes_left",
                "Processes of an earlier command still cannot be ended.",
            ));
        }
        no_secret_in(&self.processes.searched(), &self.secrets()?)?;
        let marker = self.processes.marker();
        around.marker = marker.map_err(|e| refuse(409, "no_marker", e))?;
        self.processes.check(&around).map_err(|e| {
            let message = format!("The protection does not work here: {e}");
            refuse(503, "sandbox_failed", message)
        })
    }

    /// Turns host control on for the person `by`, once every check passed.
    pub fn turn_on(&self, by: &str) -> Result<(), Refused> {
        let places = self.places()?;
        self.processes.available(&places)?;
        host_control::make_work_folder(&places)?;
        self.check()?;
        host_control::turn_on(&self.hub, &places, by, util::now_ms())
    }

    /// Turns it off and stops the running command.
    pub fn turn_off(&self, by: &str) -> Result<(), Refused> {
        host_control::turn_off(&self.hub, by, util::now_ms())?;
        if let Some((_, stop)) = &self.slot.lock().open {
            ask_to_stop(stop, Reason::TurnedOff);
        }
        Ok(())
    }

    pub fn set_folders(&self, folders: &[Folder], by: &str) -> Result<(), Refused> {
        host_control::set_folders(&self.hub, folders, &self.places()?, by, util::now_ms())
    }

    /// `{on, available, reason, work_folder, folders, user, machine, shell}` for the page. A
    /// folder that the rules forbid by now has a `problem`.
    pub fn settings(&self) -> Result<Value, Refused> {
        let places = self.places()?;
        let setting = host_control::load(&self.hub)?;
        let reason = self.processes.available(&places).err().map(|e| e.message);
        let folders: Vec<Value> = setting
            .folders
            .iter()
            .map(|f| {
                let mut v = f.to_json();
                if let Err(e) = host_control::check_folder(&f.path, f.access, &places) {
                    v["problem"] = json!(e.message);
                }
                v
            })
            .collect();
        let mut v = facts();
        v["on"] = json!(setting.on);
        v["available"] = json!(reason.is_none());
        v["reason"] = json!(reason);
        v["work_folder"] = json!(places.work_folder());
        v["folders"] = json!(folders);
        Ok(v)
    }
}

fn ask_to_stop(stop: &Stop, reason: Reason) {
    let mut stop = stop.lock().unwrap_or_else(PoisonError::into_inner);
    stop.get_or_insert(reason);
}

fn secret_in_command() -> Refused {
    refuse(
        409,
        "secret_in_command",
        "The command holds a secret of the hub. It was not stored.",
    )
}

/// The user a command runs as.
fn user() -> String {
    let user = nix::unistd::User::from_uid(nix::unistd::getuid());
    user.ok().flatten().map_or_else(util::who, |u| u.name)
}

/// `{user, machine, shell}`: what the card shows beside a command.
pub fn facts() -> Value {
    json!({"user": user(), "machine": sysinfo::System::host_name().unwrap_or_default(),
        "shell": shell()})
}

/// The shell of a command.
pub fn shell() -> &'static str {
    if Path::new("/bin/bash").exists() {
        "/bin/bash"
    } else {
        "/bin/sh"
    }
}

/// Listens to a command until it has ended.
struct Follow<'a> {
    stop: &'a Stop,
    limit: Duration,
    told: &'a Sender<Result<(), Refused>>,
    output: &'a mut Output,
    store: &'a dyn Fn(&str, u64),
}

impl Follow<'_> {
    fn until_it_ends(&mut self, running: &mut dyn Running) -> End {
        let mut started = Instant::now();
        let mut ready = false;
        // Why it has to end, and since when.
        let mut ending: Option<(End, Instant)> = None;
        let (mut stored_at, mut stored) = (started, String::new());
        loop {
            let reason = match &ending {
                None => self.reason(started, ready),
                Some((_, since)) if since.elapsed() >= ENDING => return self.lost(ending, ready),
                Some(_) => None,
            };
            if let Some(end) = reason {
                running.stop();
                ending = Some((end, Instant::now()));
            }
            match running.next(Duration::from_millis(100)) {
                None => {}
                Some(Frame::Ready) => {
                    ready = true;
                    started = Instant::now();
                    let _ = self.told.send(Ok(()));
                }
                Some(Frame::Failed { check, why }) => {
                    return End::not_started(&check, &format!("{check}: {why}"));
                }
                Some(Frame::Output(bytes)) => {
                    if !self.output.push(&bytes) && ending.is_none() {
                        running.stop();
                        ending = Some((End::of(State::OutputLimit, started), Instant::now()));
                    }
                }
                Some(Frame::Ended { exit, left }) => {
                    let end = match ending {
                        Some((end, _)) => end,
                        None if ready => End::done(exit),
                        None => End::not_started("supervisor", "The sandbox ended early."),
                    };
                    return End { left, ..end };
                }
                Some(Frame::Lost) => return self.lost(ending, ready),
            }
            if ready && stored_at.elapsed() >= STORE_EVERY {
                let (text, cut) = self.output.so_far();
                if text != stored {
                    (self.store)(&text, cut);
                    stored = text;
                }
                stored_at = Instant::now();
            }
        }
    }

    /// Why the command has to end now.
    fn reason(&self, started: Instant, ready: bool) -> Option<End> {
        let asked = *self.stop.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reason) = asked {
            return Some(match reason {
                Reason::Person => End::of(State::Stopped, started),
                Reason::TurnedOff => End::turned_off(started),
                Reason::HubStops => End::interrupted("hub_stopped", false),
            });
        }
        let limit = if ready { self.limit } else { STARTING };
        (started.elapsed() >= limit).then(|| match ready {
            true => End::of(State::TimedOut, started),
            false => End::not_started("start", "The sandbox did not start in time."),
        })
    }

    /// The supervisor is gone or does not answer any more.
    fn lost(&self, ending: Option<(End, Instant)>, ready: bool) -> End {
        let end = match ending {
            Some((end, _)) => end,
            None if ready => End::interrupted("supervisor_lost", false),
            None => End::not_started("supervisor", "The sandbox ended before the command."),
        };
        End { lost: true, ..end }
    }
}

#[cfg(test)]
mod tests;

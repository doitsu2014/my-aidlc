//! The first and the last thing that `dtech-aidlc-web` does: it reads the journal of an update
//! before anything else, and becomes another version of itself with `exec`. The process number,
//! the arguments and the environment stay, so systemd, launchd and a terminal all keep it.

use super::Ending;
use dtech_aidlc_core::home;
use dtech_aidlc_core::update::journal::{self, AtStart, Trial};
use dtech_aidlc_core::update::Version;
use std::os::unix::process::CommandExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

type Served = Result<Ending, String>;

/// Runs `serve` with the trial of a new version, if this is its first start, and then goes on
/// with the version that the end asks for. Returns the exit code.
pub(super) fn run(serve: impl FnOnce(Option<Arc<Trial>>) -> Served) -> Result<u8, String> {
    let home = home::dir()?;
    // Read now: after a replacement Linux gives another name.
    let program = program()?;
    let trial = match journal::at_start(&home, &program, Version::running()) {
        AtStart::Serve => None,
        AtStart::Prove(trial) => Some(Arc::new(trial)),
        AtStart::Become(old) => {
            eprintln!("update: the new version did not serve; going back to the old one");
            return Err(become_program(&old));
        }
    };
    let Some(trial) = trial else {
        return end(&home, &program, serve(None));
    };
    let served = catch_unwind(AssertUnwindSafe(|| serve(Some(Arc::clone(&trial)))))
        .unwrap_or_else(|_| Err("it crashed".into()));
    match served {
        Err(why) => match trial.failed(&why) {
            Ok(Some(old)) => {
                eprintln!("update: {why}; going back to the old version");
                Err(become_program(&old))
            }
            Ok(None) => Err(why),
            Err(undo) => Err(format!("{why}. {undo}")),
        },
        Ok(Ending::Stopped) => {
            trial.stopped();
            Ok(0)
        }
        replaced => end(&home, &program, replaced),
    }
}

/// The path of this program, without links.
fn program() -> Result<PathBuf, String> {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("cannot find the path of this program: {e}"))
}

fn end(home: &Path, program: &Path, served: Served) -> Result<u8, String> {
    // The hold lives until `exec`, so nobody else updates or starts a trial in between.
    let _hold = match served? {
        Ending::Stopped => return Ok(0),
        Ending::Replaced(hold) => hold,
    };
    eprintln!("update: starting the new version");
    let why = become_program(program);
    journal::not_started(home, &format!("The new version did not start: {why}."))?;
    eprintln!("update: {why}; going back to the old version");
    Err(become_program(program))
}

/// Replaces this process by `program`. It returns only when that fails, with the reason.
fn become_program(program: &Path) -> String {
    let mut args = std::env::args_os();
    let mut command = Command::new(program);
    if let Some(name) = args.next() {
        command.arg0(name);
    }
    let e = command.args(args).exec();
    format!("cannot start {}: {e}", program.display())
}

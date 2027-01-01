//! The adapter for macOS: whether it can be used here, and how a command is put in its sandbox.

use super::{marker_paths, parameters, profile, raw, PROGRAMS, SETTINGS};
use crate::ask::{refuse, Refused};
use crate::host_control::{fixed_list_conflict, Folder, Places};
use crate::host_run::job::Job;
use crate::host_sandbox::{Checked, HostSandbox};
use nix::errno::Errno;
use nix::fcntl::{fcntl, open, FcntlArg, OFlag};
use nix::sys::stat::{fstat, Mode};
use std::ffi::CString;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The adapter for macOS.
pub struct MacOs;

impl HostSandbox for MacOs {
    fn available(&self, places: &Places) -> Result<(), Refused> {
        let no = |code, message: &str| Err(refuse(409, code, message));
        if !Path::new(SANDBOX_EXEC).exists() {
            return no("sandbox_exec_missing", "This macOS has no sandbox-exec.");
        }
        let user = nix::unistd::getuid();
        if user.is_root() || nix::unistd::geteuid().is_root() {
            return no(
                "admin_user",
                "The hub runs with administrator rights. Host control needs a normal user.",
            );
        }
        can_search().map_err(|why| refuse(409, "no_marker", why))?;
        fixed_list_conflict(&readable(), places)
    }
}

/// Whether the processes of a command could be found again: this process has no sandbox, and the
/// system says so.
pub fn can_search() -> Result<(), String> {
    match may_read(std::process::id() as i32, &marker_paths(0).0) {
        Some(true) => Ok(()),
        Some(false) => Err("The hub runs in a sandbox itself.".into()),
        None => Err("This macOS does not say which sandbox a process has.".into()),
    }
}

fn may_read(pid: i32, path: &str) -> Option<bool> {
    let path = CString::new(path).ok()?;
    raw::allows(pid, c"file-read-data", Some(&path))
}

/// Whether the process is in the sandbox of the action with this marker.
pub fn is_marked(pid: i32, marker: u64) -> bool {
    let (own, other) = marker_paths(marker);
    may_read(pid, &own) == Some(true) && may_read(pid, &other) == Some(false)
}

/// `sandbox-exec` with the rules of `job` and then `program`, which stays the same process. In a
/// process group of its own, so that the check can ask for the priority of its group.
pub fn confined(program: &Path, job: &Job) -> io::Result<Command> {
    let program = program.canonicalize()?;
    let folders: Vec<Folder> = job.folders.iter().map(|c| c.folder.clone()).collect();
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-p")
        .arg(profile(&folders, job.marker))
        .args(parameters(&program, &folders))
        .arg(&program)
        .process_group(0);
    Ok(command)
}

impl Checked {
    /// Opens the folder without following a last link, and keeps who it is. Nothing below it is
    /// opened.
    pub fn new(folder: Folder) -> Result<Checked, String> {
        let fail = |e: Errno| format!("{}: {e}", folder.path.display());
        let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let fd = open(&folder.path, flags, Mode::empty()).map_err(fail)?;
        let mut real = PathBuf::new();
        fcntl(&fd, FcntlArg::F_GETPATH(&mut real)).map_err(fail)?;
        if real != folder.path {
            return Err(format!(
                "{} leads to {} by now",
                folder.path.display(),
                real.display()
            ));
        }
        let stat = fstat(&fd).map_err(fail)?;
        Ok(Checked {
            device: stat.st_dev as u64,
            inode: stat.st_ino,
            folder,
        })
    }
}

/// The files that every command can read and that a person may have put a secret in.
pub fn searched() -> Vec<PathBuf> {
    let programs = [
        "/usr/local/bin",
        "/usr/local/sbin",
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
    ];
    let all = SETTINGS.iter().chain(&programs).map(PathBuf::from);
    all.filter(|p| p.exists()).collect()
}

/// All paths that every command can read, and where they lead when they are links.
pub fn readable() -> Vec<PathBuf> {
    let written = PROGRAMS.iter().chain(SETTINGS).map(PathBuf::from);
    let mut all: Vec<PathBuf> = written.filter(|p| p.exists()).collect();
    let real: Vec<PathBuf> = all.iter().filter_map(|p| p.canonicalize().ok()).collect();
    all.extend(real);
    all
}

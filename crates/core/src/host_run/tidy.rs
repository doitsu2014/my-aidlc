//! Empties the folder for temporary files. A command may have left links, pipes, closed folders
//! or a very deep tree there. So this runs inside the sandbox, goes from open folder to open
//! folder, and removes a link itself, never what it leads to.

use super::inner::TEMPORARY;
use super::job::{Job, Program};
use super::supervise::{complete, Failure};
use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{open, AtFlags, OFlag};
#[cfg(target_os = "linux")]
use nix::fcntl::{openat, AT_FDCWD};
use nix::sys::stat::{fchmodat, fstat, fstatat, mkdirat, FchmodatFlags, FileStat, Mode, SFlag};
use nix::unistd::{unlinkat, UnlinkatFlags};
use std::ffi::{CStr, CString};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

/// The name of the check when this fails.
pub const FAILED: &str = "tidy";

/// A deep tree takes long, because Landlock looks at each folder above for each access. What was
/// removed until then stays removed, so the next try goes on from there.
const LONGEST: Duration = Duration::from_secs(60);

/// Starts `host-supervise` for it. The job has the task [`super::job::Task::Tidy`].
pub fn run(supervisor: &Program, job: &Job) -> Result<(), Failure> {
    complete(supervisor, job, LONGEST)
}

/// Replaces [`TEMPORARY`] in `work` by an empty folder. The rules must be in force.
pub(super) fn empty(work: &Path) -> Result<(), String> {
    let fail = |e: Errno| format!("{TEMPORARY} in {}: {e}", work.display());
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let work_folder = open(work, flags, Mode::empty()).map_err(fail)?;
    let name = CString::new(TEMPORARY).map_err(|e| e.to_string())?;
    match fstatat(&work_folder, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(Errno::ENOENT) => {}
        Err(e) => return Err(fail(e)),
        Ok(stat) => {
            if is_folder(&stat) {
                remove_tree(&work_folder, &name).map_err(fail)?;
            } else {
                unlinkat(&work_folder, name.as_c_str(), UnlinkatFlags::NoRemoveDir)
                    .map_err(fail)?;
            }
        }
    }
    mkdirat(&work_folder, name.as_c_str(), Mode::S_IRWXU).map_err(fail)
}

/// A folder on the way down: its name, and who its parent is.
struct Step {
    name: CString,
    parent: (u64, u64),
}

/// Removes the folder `name` in `top` with all below it. Only one folder is open at a time, so
/// the depth does not matter.
fn remove_tree(top: &OwnedFd, name: &CStr) -> Result<(), Errno> {
    let mut way = vec![Step {
        name: name.to_owned(),
        parent: identity(&fstat(top)?),
    }];
    let mut here = enter(top, name)?;
    while let Some(step) = way.last() {
        if let Some(name) = remove_up_to_a_full_folder(&mut here)? {
            let parent = identity(&fstat(&here)?);
            here = enter(&here, &name)?;
            way.push(Step { name, parent });
            continue;
        }
        let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        let parent = Dir::openat(&here, "..", flags, Mode::empty())?;
        // Somebody moved the folder meanwhile: the name would mean something else there.
        if identity(&fstat(&parent)?) != step.parent {
            return Err(Errno::EAGAIN);
        }
        unlinkat(&parent, step.name.as_c_str(), UnlinkatFlags::RemoveDir)?;
        here = parent;
        way.pop();
    }
    Ok(())
}

/// Removes what is in `folder`, until all is gone or a folder is found that is not empty.
fn remove_up_to_a_full_folder(folder: &mut Dir) -> Result<Option<CString>, Errno> {
    let place = folder
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| Errno::EMFILE)?;
    for entry in folder.iter() {
        let entry = entry?;
        let name = entry.file_name();
        if [c".", c".."].contains(&name) {
            continue;
        }
        let stat = fstatat(&place, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
        if !is_folder(&stat) {
            unlinkat(&place, name, UnlinkatFlags::NoRemoveDir)?;
            continue;
        }
        match unlinkat(&place, name, UnlinkatFlags::RemoveDir) {
            Ok(()) => {}
            Err(Errno::ENOTEMPTY | Errno::EEXIST) => return Ok(Some(name.to_owned())),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Opens the folder `name` without following a link. One that its mode closes is opened for its
/// owner first, through the handle: so it is this folder and no other.
fn enter(parent: impl AsFd, name: &CStr) -> Result<Dir, Errno> {
    let folder = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    #[cfg(target_os = "linux")]
    let handle = openat(&parent, name, folder | OFlag::O_PATH, Mode::empty())?;
    #[cfg(target_os = "linux")]
    let stat = fstat(&handle)?;
    #[cfg(target_os = "macos")]
    let stat = fstatat(&parent, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
    if !Mode::from_bits_truncate(stat.st_mode).contains(Mode::S_IRWXU) {
        #[cfg(target_os = "linux")]
        {
            let path = format!("/proc/self/fd/{}", handle.as_raw_fd());
            // The handle of a folder leads to it directly, there is no link that could be changed.
            fchmodat(
                AT_FDCWD,
                path.as_str(),
                Mode::S_IRWXU,
                FchmodatFlags::FollowSymlink,
            )?;
        }
        // There is no such handle. The name itself is changed, never what a link leads to, and
        // the sandbox holds here too.
        #[cfg(target_os = "macos")]
        fchmodat(&parent, name, Mode::S_IRWXU, FchmodatFlags::NoFollowSymlink)?;
    }
    let opened = Dir::openat(&parent, name, folder | OFlag::O_RDONLY, Mode::empty())?;
    if identity(&fstat(&opened)?) != identity(&stat) {
        return Err(Errno::EAGAIN);
    }
    Ok(opened)
}

fn is_folder(stat: &FileStat) -> bool {
    SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT == SFlag::S_IFDIR
}

// The width of these fields differs between systems.
#[allow(clippy::unnecessary_cast)]
fn identity(stat: &FileStat) -> (u64, u64) {
    (stat.st_dev as u64, stat.st_ino as u64)
}

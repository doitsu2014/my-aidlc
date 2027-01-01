//! Which files a command can use. Only the 13 rights of Landlock 1 are used on every kernel, so
//! that a command behaves the same everywhere; from version 6 on also the scope for signals.
//! Everything that no rule here names is closed.

use crate::host_control::{Access, Folder};
pub use crate::host_sandbox::Checked;
use landlock::{
    Access as _, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreatedAttr, Scope, ABI,
};
use nix::errno::Errno;
use nix::fcntl::{open, OFlag};
use nix::sys::stat::{fstat, Mode, SFlag};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

/// Read and execute. A `*` at the end of a name stands for the rest of it.
const PROGRAMS: &[&str] = &[
    "/bin",
    "/sbin",
    "/lib*",
    "/usr/bin",
    "/usr/sbin",
    "/usr/lib*",
    "/usr/libexec",
    "/usr/share",
    "/usr/include",
    "/usr/games",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/usr/local/lib",
    "/usr/local/libexec",
    "/usr/local/share",
    "/usr/local/include",
];

/// Read: what programs need of `/etc`.
const SETTINGS: &[&str] = &[
    "/etc/ld.so.*",
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/etc/hostname",
    "/etc/hosts",
    "/etc/localtime",
    "/etc/timezone",
    "/etc/lsb-release",
    "/etc/debian_version",
    "/etc/profile",
    "/etc/bash.bashrc",
    "/etc/inputrc",
    "/etc/locale.alias",
    "/etc/services",
    "/etc/protocols",
    "/etc/shells",
    "/etc/magic",
    "/etc/mime.types",
    "/etc/ssl/certs",
    "/etc/ssl/openssl.cnf",
    "/etc/terminfo",
    "/etc/fonts",
    "/etc/python3*",
];

/// Read: facts about the machine. No folder of a process, also not the caller's own: Landlock does
/// not protect the command line of another process, and one can hold the hub's token.
const PROC: &[&str] = &[
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/loadavg",
    "/proc/uptime",
    "/proc/version",
    "/proc/filesystems",
    "/proc/swaps",
    "/proc/vmstat",
    "/proc/diskstats",
    "/proc/partitions",
    "/proc/devices",
    "/proc/sys",
];

const SYSTEM: &[&str] = &[
    "/sys/devices",
    "/sys/class",
    "/sys/block",
    "/sys/bus",
    "/sys/fs/cgroup",
    "/sys/kernel/mm",
];

/// Only the names in it. Landlock applies this to every folder below too.
const NAMES: &[&str] = &["/usr", "/etc", "/proc"];

const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];

impl Checked {
    /// Opens the folder without following a last link, and keeps who it is. Nothing below it is
    /// opened.
    pub fn new(folder: Folder) -> Result<Checked, String> {
        let (fd, device, inode) = open_folder(&folder.path)?;
        let real = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        let real = real.map_err(|e| format!("{}: {e}", folder.path.display()))?;
        if real != folder.path {
            return Err(format!(
                "{} leads to {} by now",
                folder.path.display(),
                real.display()
            ));
        }
        Ok(Checked {
            folder,
            device,
            inode,
        })
    }
}

fn open_folder(path: &Path) -> Result<(OwnedFd, u64, u64), String> {
    let fail = |e: Errno| format!("{}: {e}", path.display());
    let flags = OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let fd = open(path, flags, Mode::empty()).map_err(fail)?;
    let stat = fstat(&fd).map_err(fail)?;
    // The width of these fields differs between systems.
    #[allow(clippy::unnecessary_cast)]
    let (device, inode) = (stat.st_dev as u64, stat.st_ino as u64);
    Ok((fd, device, inode))
}

/// The paths of the fixed list that exist here, as they are written.
fn existing(list: &[&str]) -> Vec<PathBuf> {
    list.iter()
        .flat_map(|pattern| match pattern.strip_suffix('*') {
            None => vec![PathBuf::from(pattern)],
            Some(start) => starting_with(Path::new(start)),
        })
        .filter(|p| p.exists())
        .collect()
}

fn starting_with(start: &Path) -> Vec<PathBuf> {
    let (Some(folder), Some(name)) = (start.parent(), start.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_name().to_string_lossy().starts_with(&*name))
        .map(|e| e.path())
        .collect()
}

/// The files that every command can read and that a person may have put a secret in.
pub fn searched() -> Vec<PathBuf> {
    let mut all = existing(SETTINGS);
    all.extend(existing(&["/usr/local/bin", "/usr/local/sbin"]));
    all
}

/// All paths that every command can read, and where they lead when they are links.
pub fn readable() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = [PROGRAMS, SETTINGS, PROC, SYSTEM]
        .into_iter()
        .flat_map(existing)
        .flat_map(|p| {
            let real = p.canonicalize().ok();
            [Some(p), real].into_iter().flatten()
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

/// The listed files of `/proc`, open. The kernel can make new objects for them when memory is
/// short, and a rule for the old one would no longer fit; an open one stays.
pub fn hold_proc() -> Vec<OwnedFd> {
    existing(PROC)
        .iter()
        .filter_map(|p| open(p, OFlag::O_PATH | OFlag::O_CLOEXEC, Mode::empty()).ok())
        .collect()
}

/// Whether this kernel has Landlock, turned on.
pub fn is_there() -> bool {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .is_ok_and(|set| set.create().is_ok())
}

/// Landlock 6: a command then cannot signal a process outside, also without the filter.
fn has_signal_scope() -> bool {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .scope(Scope::Signal)
        .is_ok_and(|s| s.create().is_ok())
}

/// Confines the calling thread, and all it starts, for good.
pub fn apply(folders: &[Checked]) -> Result<(), String> {
    apply_with(folders, &[])
}

/// [`apply`], and reading of the paths in `also`: a test passes one to see what the check says.
pub(crate) fn apply_with(folders: &[Checked], also: &[&str]) -> Result<(), String> {
    let fail = |e: landlock::RulesetError| format!("landlock: {e}");
    let read = AccessFs::ReadFile | AccessFs::ReadDir;
    let mut set = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .map_err(fail)?;
    if has_signal_scope() {
        set = set.scope(Scope::Signal).map_err(fail)?;
    }
    let mut set = set.create().map_err(fail)?;
    for (list, rights) in [
        (PROGRAMS, read | AccessFs::Execute),
        (SETTINGS, read),
        (PROC, read),
        (SYSTEM, read),
        (NAMES, AccessFs::ReadDir.into()),
        (DEVICES, AccessFs::ReadFile | AccessFs::WriteFile),
        (also, read),
    ] {
        for path in existing(list) {
            // One that cannot be opened is not opened by a command either.
            let Ok(fd) = open(&path, OFlag::O_PATH | OFlag::O_CLOEXEC, Mode::empty()) else {
                continue;
            };
            let kind = fstat(&fd).map_err(|e| format!("{}: {e}", path.display()))?;
            let is_dir = SFlag::from_bits_truncate(kind.st_mode) & SFlag::S_IFMT == SFlag::S_IFDIR;
            let rights = if is_dir {
                rights
            } else {
                rights & AccessFs::from_file(ABI::V1)
            };
            set = set.add_rule(PathBeneath::new(fd, rights)).map_err(fail)?;
        }
    }
    for checked in folders {
        let path = &checked.folder.path;
        let (fd, device, inode) = open_folder(path)?;
        if (device, inode) != (checked.device, checked.inode) {
            return Err(format!(
                "{} was replaced after it was checked",
                path.display()
            ));
        }
        let rights = folder_rights(checked.folder.access);
        set = set.add_rule(PathBeneath::new(fd, rights)).map_err(fail)?;
    }
    set.no_new_privs(true).restrict_self().map_err(fail)?;
    Ok(())
}

/// No right to execute: a program that a command built is not started as one. That is not a
/// barrier, because the system's loader can run it; it then has the rules of the command.
/// No device and no socket files either.
fn folder_rights(access: Access) -> BitFlags<AccessFs> {
    let read = AccessFs::ReadFile | AccessFs::ReadDir;
    match access {
        Access::Read => read,
        Access::Write => {
            read | AccessFs::WriteFile
                | AccessFs::RemoveDir
                | AccessFs::RemoveFile
                | AccessFs::MakeDir
                | AccessFs::MakeReg
                | AccessFs::MakeFifo
                | AccessFs::MakeSym
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_holds_programs_but_no_process_and_no_other_etc() {
        let all = readable();
        for path in ["/usr/bin", "/etc/passwd", "/proc/meminfo"] {
            assert!(all.contains(&path.into()), "{path}");
        }
        for path in all {
            let text = path.to_str().unwrap();
            let own = text
                .strip_prefix("/proc/")
                .map(|p| p.starts_with(|c: char| c.is_ascii_digit()));
            assert_ne!(own, Some(true), "{text}");
            for closed in [
                "/",
                "/usr",
                "/etc",
                "/proc",
                "/home",
                "/run",
                "/tmp",
                "/etc/environment",
            ] {
                assert_ne!(text, closed);
            }
        }
    }

    #[test]
    fn folder_rights_have_no_execute_device_or_socket() {
        for access in [Access::Read, Access::Write] {
            let refused =
                AccessFs::Execute | AccessFs::MakeSock | AccessFs::MakeChar | AccessFs::MakeBlock;
            assert!((folder_rights(access) & refused).is_empty());
        }
        assert!(!folder_rights(Access::Read).contains(AccessFs::WriteFile));
    }

    #[test]
    fn checked_does_not_follow_a_last_link() {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-checked-{}", crate::util::uniq()));
        std::fs::create_dir_all(d.join("real")).unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("link")).unwrap();
        let of = |name: &str| {
            Checked::new(Folder {
                path: d.join(name),
                access: Access::Read,
            })
        };
        assert!(of("real").is_ok());
        assert!(of("link").is_err());
        assert!(of("none").is_err());
    }
}

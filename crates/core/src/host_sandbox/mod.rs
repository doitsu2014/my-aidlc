//! The sandbox around a host command of the Assistant: the port, and its adapters for each
//! system. Without an adapter that can prove its protection, no command runs.

use crate::ask::Refused;
use crate::host_control::{Folder, Places};

/// The rules of the Linux sandbox. The tables are plain data and are tested on every system.
#[cfg(any(target_os = "linux", test))]
pub mod linux;
#[cfg(any(target_os = "macos", test))]
pub mod macos;
pub mod none;

/// A listed folder as the hub opened and checked it.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub folder: Folder,
    pub device: u64,
    pub inode: u64,
}

/// What keeps a command away from the hub.
pub trait HostSandbox: Send + Sync {
    /// Whether this machine can protect the hub, as far as can be seen from outside. The check
    /// from the inside follows before each command.
    fn available(&self, places: &Places) -> Result<(), Refused>;
}

/// What this system has. None of them is weaker than another: without one, nothing runs.
#[cfg(unix)]
pub fn processes() -> Box<dyn crate::host_run::Processes> {
    #[cfg(target_os = "linux")]
    return Box::new(linux::Linux);
    #[cfg(target_os = "macos")]
    return match macos::STILL_OPEN {
        Some(why) => Box::new(none::NoSandbox::because("macos_unproven", why)),
        None => Box::new(macos::MacOs),
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Box::new(none::NoSandbox::default())
}

//! The sandbox around a host command of the Assistant.

/// The rules of the Linux sandbox. The tables are plain data and are tested on every system.
#[cfg(any(target_os = "linux", test))]
pub mod linux;

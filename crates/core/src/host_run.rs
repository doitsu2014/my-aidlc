//! One command of the Assistant on the hub's machine, after a person confirmed it.

#[cfg(target_os = "linux")]
pub mod check;
#[cfg(target_os = "linux")]
pub mod inner;
#[cfg(target_os = "linux")]
pub mod job;
pub mod output;

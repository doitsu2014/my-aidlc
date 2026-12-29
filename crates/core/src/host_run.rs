//! One command of the Assistant on the hub's machine, after a person confirmed it.

#[cfg(target_os = "linux")]
pub mod check;
#[cfg(target_os = "linux")]
pub mod ending;
#[cfg(target_os = "linux")]
pub mod inner;
#[cfg(target_os = "linux")]
pub mod job;
#[cfg(target_os = "linux")]
pub mod marker;
pub mod output;
#[cfg(target_os = "linux")]
pub mod protection;
#[cfg(target_os = "linux")]
pub mod supervise;
#[cfg(target_os = "linux")]
pub mod tidy;

//! A system without a sandbox: it refuses everything.

use super::HostSandbox;
use crate::ask::{refuse, Refused};
use crate::host_control::Places;

pub struct NoSandbox;

impl HostSandbox for NoSandbox {
    fn available(&self, _: &Places) -> Result<(), Refused> {
        Err(refuse(
            409,
            "no_sandbox",
            "Host control needs a sandbox, and there is none for this system.",
        ))
    }
}

/// Never asked: nothing is available.
#[cfg(unix)]
mod processes {
    use super::NoSandbox;
    use crate::host_control::Folder;
    use crate::host_run::{Around, Order, Processes, Running};
    use crate::host_sandbox::Checked;
    use std::path::PathBuf;

    const NOTHING: &str = "there is no sandbox for this system";

    impl Processes for NoSandbox {
        fn open(&self, _: Folder) -> Result<Checked, String> {
            Err(NOTHING.into())
        }
        fn searched(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn marker(&self) -> Result<u64, String> {
            Err(NOTHING.into())
        }
        fn start(&self, _: &Around, _: &Order) -> Result<Box<dyn Running>, String> {
            Err(NOTHING.into())
        }
        fn sweep(&self, _: u64) -> bool {
            false
        }
        fn tidy(&self, _: &Around) -> Result<(), String> {
            Err(NOTHING.into())
        }
        fn check(&self, _: &Around) -> Result<(), String> {
            Err(NOTHING.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sandbox_is_never_available() {
        let e = NoSandbox.available(&Places::default()).unwrap_err();
        assert_eq!((e.status, e.code), (409, "no_sandbox"));
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sandbox_is_never_available() {
        let e = NoSandbox.available(&Places::default()).unwrap_err();
        assert_eq!((e.status, e.code), (409, "no_sandbox"));
    }
}

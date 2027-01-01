//! Linux: Landlock for files and seccomp for system calls.

pub mod calls;
pub mod filter;
#[cfg(target_os = "linux")]
pub mod landlock;
#[cfg(target_os = "linux")]
pub mod limits;
#[cfg(target_os = "linux")]
pub(crate) mod raw;

/// One rule that a test leaves out. No program outside the tests of this crate can do that.
#[cfg(all(test, target_os = "linux"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Missing {
    Files,
    Processes,
    Sockets,
    Kill,
    FcntlOwner,
    IoctlOwner,
    PriorityByNumber,
    PriorityOfUser,
    SocketpairType,
    Futex,
    Watching,
    SharedIo,
    OpenFlags,
    Marker,
    CrashLimit,
    LowHalf,
    UnknownNumbers,
    Filter,
}

#[cfg(target_os = "linux")]
mod available {
    use super::{filter::Arch, landlock, limits};
    use crate::ask::{refuse, Refused};
    use crate::host_control::{fixed_list_conflict, Places};
    use crate::host_sandbox::HostSandbox;

    /// The adapter for Linux.
    pub struct Linux;

    impl HostSandbox for Linux {
        fn available(&self, places: &Places) -> Result<(), Refused> {
            let read = |path: &str| {
                std::fs::read_to_string(path)
                    .map_err(|e| refuse(409, "no_proc", format!("{path} cannot be read: {e}")))
            };
            let (hard_marker, hard_crash) =
                limits::hard().map_err(|e| refuse(409, "no_marker", e))?;
            Facts {
                landlock: landlock::is_there(),
                known_processor: Arch::current().is_some(),
                status: read("/proc/self/status")?,
                core_pattern: read("/proc/sys/kernel/core_pattern")?,
                hard_marker,
                hard_crash,
            }
            .judge()?;
            fixed_list_conflict(&landlock::readable(), places)
        }
    }

    /// What decides whether this machine can protect the hub.
    pub(super) struct Facts {
        pub landlock: bool,
        pub known_processor: bool,
        /// `/proc/self/status`.
        pub status: String,
        pub core_pattern: String,
        pub hard_marker: u64,
        pub hard_crash: u64,
    }

    impl Facts {
        pub(super) fn judge(&self) -> Result<(), Refused> {
            let no = |code, message: &str| Err(refuse(409, code, message));
            if !self.landlock || !self.known_processor {
                return no(
                    "landlock_missing",
                    "Host control needs Linux 5.13 or newer with Landlock, on x86_64 or aarch64.",
                );
            }
            if is_administrator(&self.status) {
                return no(
                    "admin_user",
                    "The hub runs with administrator rights. Host control needs a normal user.",
                );
            }
            if self.hard_marker < limits::SMALLEST_HARD_MARKER {
                return no(
                    "no_marker",
                    "The hard limit for message queues (ulimit -Hq) is under 1024, so the \
                     processes of a command could not be found again.",
                );
            }
            if self.hard_crash < limits::CRASH {
                return no(
                    "crash_limit",
                    "The hard limit for crash files (ulimit -Hc) is 0, which does not stop a \
                     crash helper outside the sandbox. Raise it for the hub.",
                );
            }
            if self.core_pattern.trim_start().starts_with('@') {
                return no(
                    "crash_socket",
                    "This system sends crashes to a socket, which would leave the sandbox.",
                );
            }
            Ok(())
        }
    }

    /// Whether one of the four user ids is 0 or one of the four sets of capabilities that count is
    /// not empty. The bounding set is full for every normal user, so it does not count. What cannot
    /// be read counts as an administrator.
    fn is_administrator(status: &str) -> bool {
        let fields = |name: &str| -> Vec<&str> {
            status
                .lines()
                .find_map(|l| l.strip_prefix(name))
                .map(|rest| rest.split_whitespace().collect())
                .unwrap_or_default()
        };
        let ids = fields("Uid:");
        let no_ids = ids.len() != 4 || ids.contains(&"0");
        no_ids
            || ["CapEff:", "CapPrm:", "CapInh:", "CapAmb:"]
                .iter()
                .any(|set| {
                    let bits = fields(set);
                    bits.len() != 1 || !bits[0].bytes().all(|b| b == b'0')
                })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const STATUS: &str =
            "Name:\thub\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n\
            CapInh:\t0000000000000000\nCapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n\
            CapBnd:\t000001ffffffffff\nCapAmb:\t0000000000000000\n";

        fn facts() -> Facts {
            Facts {
                landlock: true,
                known_processor: true,
                status: STATUS.into(),
                core_pattern: "|/usr/bin/helper %p\n".into(),
                hard_marker: 819_200,
                hard_crash: u64::MAX,
            }
        }

        fn code(facts: Facts) -> &'static str {
            facts.judge().map_or_else(|e| e.code, |()| "ok")
        }

        #[test]
        fn bounding_set_alone_is_accepted() {
            assert_eq!(code(facts()), "ok");
        }

        #[test]
        fn capability_in_any_of_four_sets_is_refused() {
            for set in ["CapInh", "CapPrm", "CapEff", "CapAmb"] {
                let empty = format!("{set}:\t0000000000000000");
                let one = format!("{set}:\t0000000000000400");
                let status = STATUS.replace(&empty, &one);
                assert_ne!(status, STATUS);
                assert_eq!(code(Facts { status, ..facts() }), "admin_user", "{set}");
            }
        }

        #[test]
        fn user_0_in_any_of_four_ids_is_refused() {
            for at in 0..4 {
                let ids: Vec<&str> = (0..4).map(|i| if i == at { "0" } else { "1000" }).collect();
                let status = STATUS.replacen("1000\t1000\t1000\t1000", &ids.join("\t"), 1);
                assert_eq!(code(Facts { status, ..facts() }), "admin_user", "{at}");
            }
            for status in [String::new(), STATUS.replace("CapAmb", "CapXyz")] {
                assert_eq!(code(Facts { status, ..facts() }), "admin_user");
            }
        }

        #[test]
        fn core_pattern_with_at_sign_is_refused() {
            for (core_pattern, expected) in [
                ("@/run/crash.sock", "crash_socket"),
                ("@@/run/crash.sock", "crash_socket"),
                ("core", "ok"),
                ("/tmp/core-@%p", "ok"),
            ] {
                let core_pattern = core_pattern.to_owned();
                assert_eq!(
                    code(Facts {
                        core_pattern,
                        ..facts()
                    }),
                    expected
                );
            }
        }

        #[test]
        fn limits_that_are_too_small_are_refused() {
            assert_eq!(
                code(Facts {
                    hard_marker: 1_023,
                    ..facts()
                }),
                "no_marker"
            );
            assert_eq!(
                code(Facts {
                    hard_marker: 1_024,
                    ..facts()
                }),
                "ok"
            );
            assert_eq!(
                code(Facts {
                    hard_crash: 0,
                    ..facts()
                }),
                "crash_limit"
            );
            assert_eq!(
                code(Facts {
                    landlock: false,
                    ..facts()
                }),
                "landlock_missing"
            );
        }

        /// Run again by [`administrators_are_refused_for_real`], in a namespace.
        #[test]
        fn child_says_whether_it_is_available() {
            if std::env::var_os("HOST_TEST_AVAILABLE").is_some() {
                let places = Places::default();
                let code = Linux.available(&places).map_or_else(|e| e.code, |()| "ok");
                println!("available: {code}");
            }
        }

        /// AC36 with a real user 0, a real capability and a real limit.
        #[test]
        fn administrators_are_refused_for_real() {
            let test = "host_sandbox::linux::available::tests::child_says_whether_it_is_available";
            let shell = |script: &str| {
                std::process::Command::new("bash")
                    .args(["-c", script])
                    .arg(std::env::current_exe().unwrap())
                    .env("HOST_TEST_AVAILABLE", "1")
                    .output()
                    .unwrap()
            };
            let user_0 = "unshare -Ur";
            let with_capabilities = "unshare --user --map-current-user --keep-caps";
            for (before, expected) in [
                ("exec", "ok"),
                (user_0, "admin_user"),
                (with_capabilities, "admin_user"),
                ("ulimit -q 1000 && exec", "no_marker"),
                ("ulimit -c 0 && exec", "crash_limit"),
            ] {
                if before.starts_with("unshare") {
                    let namespace = shell(&format!("{before} true"));
                    if !namespace.status.success() {
                        // Some systems refuse user namespaces; CI must not skip it there.
                        let error = String::from_utf8_lossy(&namespace.stderr);
                        assert!(std::env::var_os("HOST_CONTRACT").is_none(), "{error}");
                        continue;
                    }
                }
                let out = shell(&format!("{before} \"$0\" --exact {test} --nocapture"));
                let text = String::from_utf8_lossy(&out.stdout);
                let error = String::from_utf8_lossy(&out.stderr);
                let answer = format!("available: {expected}\n");
                assert!(text.contains(&answer), "{before}: {text}{error}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use available::Linux;

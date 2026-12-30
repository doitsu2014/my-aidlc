//! macOS: every command starts inside `sandbox-exec`, with a profile that closes everything it
//! does not name.
//!
//! No hub picks this adapter yet: see [`STILL_OPEN`]. The profile is plain text and is tested on
//! every system; whether the kernel keeps to it is asked by [`check`], before each command.
//!
//! Turning it on includes keeping descriptors from the parent of the hub away from `host-inner`.
//! Linux does that with `close_range`, which macOS does not have; here the check only refuses them.

#[cfg(target_os = "macos")]
mod adapter;
#[cfg(target_os = "macos")]
pub mod check;
#[cfg(target_os = "macos")]
pub(crate) mod raw;

#[cfg(target_os = "macos")]
pub use adapter::{can_search, confined, is_marked, readable, searched, MacOs};

use crate::host_control::{Access, Folder};
use std::ffi::OsString;
use std::path::Path;

/// Why host control is off on every Mac. The spec asks for this decision: what a rule cannot
/// refuse keeps it off until the owner decides. `None` lets the app pick the adapter; then its
/// checks decide on each machine.
pub const STILL_OPEN: Option<&str> = Some(
    "Host control is not available on macOS yet: it is not proven that a program that crashes \
     leaves nothing outside the sandbox, because macOS writes crash reports itself.",
);

/// Read and execute.
const PROGRAMS: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr",
    "/System",
    "/Library/Developer/CommandLineTools",
    "/Library/Frameworks",
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/opt/homebrew/lib",
    "/opt/homebrew/share",
    "/opt/homebrew/opt",
    "/opt/homebrew/Cellar",
];

/// Closed again below [`PROGRAMS`]: settings of the user's own services, and a second name for
/// the whole disk with the user's data.
const NOT_PROGRAMS: &[&str] = &["/usr/local/etc", "/usr/local/var", "/System/Volumes"];

/// Libraries of the system that live on another volume.
const ALSO_PROGRAMS: &[&str] = &["/System/Volumes/Preboot/Cryptexes"];

/// Read: what programs need of `/etc`, and where its `localtime` leads.
const SETTINGS: &[&str] = &[
    "/private/etc/passwd",
    "/private/etc/group",
    "/private/etc/nsswitch.conf",
    "/private/etc/hostname",
    "/private/etc/hosts",
    "/private/etc/localtime",
    "/private/etc/timezone",
    "/private/etc/profile",
    "/private/etc/bash.bashrc",
    "/private/etc/inputrc",
    "/private/etc/locale.alias",
    "/private/etc/services",
    "/private/etc/protocols",
    "/private/etc/shells",
    "/private/etc/magic",
    "/private/etc/mime.types",
    "/private/etc/ssl/certs",
    "/private/etc/ssl/openssl.cnf",
    "/private/etc/terminfo",
    "/private/etc/fonts",
    "/private/var/db/timezone",
];

/// Facts about the machine, by name. Never `kern.procargs2`: it holds the arguments and the
/// environment of any process, and one can hold the hub's token.
const FACTS: &[&str] = &[
    "hw.activecpu",
    "hw.byteorder",
    "hw.cachelinesize",
    "hw.cpufamily",
    "hw.cputype",
    "hw.logicalcpu",
    "hw.logicalcpu_max",
    "hw.machine",
    "hw.memsize",
    "hw.model",
    "hw.ncpu",
    "hw.pagesize",
    "hw.pagesize_compat",
    "hw.physicalcpu",
    "hw.physicalcpu_max",
    "kern.argmax",
    "kern.boottime",
    "kern.hostname",
    "kern.maxfilesperproc",
    "kern.maxproc",
    "kern.ngroups",
    "kern.osproductversion",
    "kern.osrelease",
    "kern.ostype",
    "kern.osversion",
    "kern.usrstack64",
    "kern.version",
    "sysctl.proc_cputype",
    "vm.loadavg",
];

/// Only root can make a file there. Nobody does: the profile of an action names one that it could
/// read, and by this rule its processes are found again.
const MARKERS: &str = "/private/var/empty/dtech-aidlc-command";

/// The path that only processes with this marker may read, and one that they may not. A process
/// without a sandbox may read both, one in another sandbox none.
pub fn marker_paths(marker: u64) -> (String, String) {
    let own = format!("{MARKERS}-{marker}");
    let other = format!("{own}-other");
    (own, other)
}

/// The rules of one action. The last rule that fits decides. No path of a person is part of the
/// text: it only names the [`parameters`], so a path cannot become a rule.
pub fn profile(folders: &[Folder], marker: u64) -> String {
    let all = |kind: &str, paths: &[&str]| -> String {
        let filters: Vec<String> = paths.iter().map(|p| format!("({kind} \"{p}\")")).collect();
        filters.join("\n  ")
    };
    let mut text = format!(
        "(version 1)
(deny default)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow file-read* file-map-executable process-exec*
  {programs})
(deny file-read* file-map-executable process-exec*
  {not_programs})
(allow file-read* file-map-executable process-exec*
  {also_programs}
  (literal (param \"PROGRAM\")))
(allow file-read-metadata)
(allow file-read*
  (literal \"/\")
  (literal \"/dev/zero\")
  (literal \"/dev/random\")
  (literal \"/dev/urandom\")
  {settings})
(allow file-read* file-write-data (literal \"/dev/null\"))
(allow sysctl-read
  {facts})
",
        programs = all("subpath", PROGRAMS),
        not_programs = all("subpath", NOT_PROGRAMS),
        also_programs = all("subpath", ALSO_PROGRAMS),
        settings = all("subpath", SETTINGS),
        facts = all("sysctl-name", FACTS),
    );
    for (n, folder) in folders.iter().enumerate() {
        let operations = match folder.access {
            Access::Read => "file-read*",
            Access::Write => "file-read* file-write*",
        };
        text += &format!("(allow {operations} (subpath (param \"FOLDER_{n}\")))\n");
    }
    // Rights for another user, and what the hub could not remove again.
    text += "(deny file-write-setugid file-write-flags file-write-acl)\n";
    // `F_SETOWN` (6) names a process that the kernel then signals. Older systems have no rule.
    text += "(when (defined? 'system-fcntl)
  (allow system-fcntl)
  (deny system-fcntl (fcntl-command 6)))\n";
    text += "(deny network*)\n(deny mach-lookup)\n";
    text += &format!(
        "(allow file-read-data (literal \"{}\"))\n",
        marker_paths(marker).0
    );
    text
}

/// The paths that [`profile`] names, as arguments of `sandbox-exec`.
pub fn parameters(program: &Path, folders: &[Folder]) -> Vec<OsString> {
    let one = |name: String, path: &Path| {
        let mut value = OsString::from(format!("{name}="));
        value.push(path);
        [OsString::from("-D"), value]
    };
    let folders = folders.iter().enumerate();
    one("PROGRAM".into(), program)
        .into_iter()
        .chain(folders.flat_map(|(n, f)| one(format!("FOLDER_{n}"), &f.path)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str, access: Access) -> Folder {
        Folder {
            path: path.into(),
            access,
        }
    }

    fn folders() -> Vec<Folder> {
        vec![
            folder("/Users/me/dtech-aidlc-files", Access::Write),
            folder("/Users/me/x\") (allow default) (\"", Access::Read),
        ]
    }

    /// The rules of the profile, each on one line.
    fn rules(text: &str) -> Vec<String> {
        let (mut all, mut depth, mut rule) = (Vec::new(), 0, String::new());
        for c in text.chars() {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            assert!(depth >= 0, "{text}");
            rule.push(c);
            if depth == 0 && c == ')' {
                let words: Vec<&str> = rule.split_whitespace().collect();
                all.push(words.join(" "));
                rule.clear();
            }
        }
        assert_eq!((depth, rule.trim()), (0, ""), "{text}");
        all
    }

    #[test]
    fn profile_closes_everything_first() {
        let rules = rules(&profile(&folders(), 7));
        assert_eq!(rules[..2], ["(version 1)", "(deny default)"]);
        assert!(!rules.iter().any(|r| r.contains("allow default")));
    }

    /// A path with quotes stays a value.
    #[test]
    fn path_of_a_person_is_a_parameter_and_not_text() {
        let text = profile(&folders(), 7);
        assert!(!text.contains("/Users"), "{text}");
        let parameters = parameters(Path::new("/Users/me/.local/bin/web"), &folders());
        let expected = [
            "-D",
            "PROGRAM=/Users/me/.local/bin/web",
            "-D",
            "FOLDER_0=/Users/me/dtech-aidlc-files",
            "-D",
            "FOLDER_1=/Users/me/x\") (allow default) (\"",
        ];
        assert_eq!(parameters, expected);
    }

    #[test]
    fn only_a_write_folder_and_the_null_device_can_be_written() {
        let rules = rules(&profile(&folders(), 7));
        let writes: Vec<&String> = rules
            .iter()
            .filter(|r| r.starts_with("(allow") && r.contains("file-write"))
            .collect();
        assert_eq!(
            writes,
            [
                "(allow file-read* file-write-data (literal \"/dev/null\"))",
                "(allow file-read* file-write* (subpath (param \"FOLDER_0\")))",
            ]
        );
        assert!(rules.contains(&"(allow file-read* (subpath (param \"FOLDER_1\")))".into()));
    }

    /// A listed folder holds nothing that can be run, and of the hub's folder only its program.
    #[test]
    fn programs_run_only_from_the_fixed_list() {
        let text = profile(&folders(), 7);
        for rule in rules(&text) {
            if rule.starts_with("(allow") && rule.contains("process-exec") {
                assert!(!rule.contains("FOLDER"), "{rule}");
            }
        }
        assert_eq!(text.matches("PROGRAM").count(), 1);
        assert!(text.contains("(literal (param \"PROGRAM\"))"));
    }

    /// The last rule that fits decides, so these must come after what opens the folder around.
    #[test]
    fn closed_parts_come_after_the_open_folder_around_them() {
        let rules = rules(&profile(&folders(), 7));
        let at = |part: &str| {
            let found = rules.iter().position(|r| r.contains(part));
            found.unwrap_or_else(|| panic!("{part}"))
        };
        assert!(at("\"/usr\"") < at("(deny file-read*"));
        for closed in NOT_PROGRAMS {
            assert_eq!(at(closed), at("(deny file-read*"), "{closed}");
        }
        assert!(at("(deny file-read*") < at("Cryptexes"));
        assert!(at("FOLDER_1") < at("(deny file-write-setugid"));
    }

    #[test]
    fn nothing_opens_a_way_to_another_process() {
        let rules = rules(&profile(&folders(), 7));
        let operations: Vec<&str> = rules
            .iter()
            .filter_map(|r| r.strip_prefix("(allow ")?.split('(').next())
            .flat_map(str::split_whitespace)
            .collect();
        for closed in ["network", "mach", "ipc", "iokit", "job", "system-s"] {
            let opens = |o: &&&str| o.starts_with(closed);
            assert_eq!(operations.iter().find(opens), None, "{closed}");
        }
        for operation in ["signal", "process-info*"] {
            let rule = format!("(allow {operation} (target same-sandbox))");
            assert!(rules.contains(&rule), "{rule}");
        }
        assert!(FACTS.iter().all(|f| !f.contains("proc")
            || [
                "kern.maxproc",
                "kern.maxfilesperproc",
                "sysctl.proc_cputype"
            ]
            .contains(f)));
    }

    #[test]
    fn marker_opens_one_path_and_not_the_other() {
        let (own, other) = marker_paths(4_711);
        let text = profile(&folders(), 4_711);
        assert!(text.contains(&format!("(allow file-read-data (literal \"{own}\"))")));
        assert!(!text.contains(&other));
        assert!(!profile(&folders(), 471).contains(&format!("\"{own}\"")));
    }

    /// The app picks no sandbox here, and says why.
    #[test]
    #[cfg(target_os = "macos")]
    fn host_control_is_off_with_its_reason() {
        use crate::host_control::Places;
        let e = crate::host_sandbox::processes().available(&Places::default());
        let e = e.unwrap_err();
        assert_eq!((e.status, e.code), (409, "macos_unproven"));
        assert_eq!(Some(e.message.as_str()), STILL_OPEN);
    }
}

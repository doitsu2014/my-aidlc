//! Host control: whether the Assistant may propose commands for the hub's machine, and which
//! folders these commands may use. The rules here only compare resolved paths and text.

use crate::ask::{refuse, Refused};
use std::path::{Component, Path, PathBuf};

/// The folder in the user's home that every command can write.
pub const WORK_FOLDER: &str = "dtech-aidlc-files";
pub const COMMAND_CHARS: usize = 8_000;

/// What a command may do in a listed folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    Read,
    Write,
}

/// A folder a person listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub path: PathBuf,
    pub access: Access,
}

/// The places of this machine that the folder rules protect, as resolved paths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    /// The hub home, the secret folder, and every registered hub and repo.
    pub hub_data: Vec<PathBuf>,
    /// The folders of the programs the hub runs, and those on its `PATH`.
    pub programs: Vec<PathBuf>,
    /// System folders that stay closed.
    pub closed: Vec<PathBuf>,
    /// The user's home.
    pub home: PathBuf,
    /// Windows drives are below `/mnt`.
    pub wsl: bool,
}

/// One folder is the other or is inside it.
fn overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn no_folder(code: &'static str, path: &Path, why: &str) -> Refused {
    refuse(400, code, format!("{} {why}", path.display()))
}

/// Whether a person may list `path`, a resolved path, with this access.
pub fn check_folder(path: &Path, access: Access, places: &Places) -> Result<(), Refused> {
    let plain = |c: Component| matches!(c, Component::RootDir | Component::Normal(_));
    if !path.is_absolute() || !path.components().all(plain) {
        let why = "is not a full path without `..`.";
        return Err(no_folder("folder_not_full", path, why));
    }
    let meets = |list: &[PathBuf]| list.iter().any(|p| overlap(path, p));
    if meets(&places.hub_data) {
        let why = "is, holds or is inside data of the hub, a registered hub or a registered repo.";
        return Err(no_folder("folder_hub_data", path, why));
    }
    if meets(&places.closed) {
        let why = "is, holds or is inside a system folder that stays closed.";
        return Err(no_folder("folder_closed", path, why));
    }
    if is_too_wide(path, places) {
        let why = "holds too much: choose a folder inside it.";
        return Err(no_folder("folder_too_wide", path, why));
    }
    if is_private(path, places) {
        let why = "is where programs keep their settings and logins.";
        return Err(no_folder("folder_private", path, why));
    }
    if access == Access::Write && (meets(&places.programs) || overlap(path, Path::new("/etc"))) {
        let why = "holds programs or system settings: it can only be listed as \"Read\".";
        return Err(no_folder("folder_programs", path, why));
    }
    Ok(())
}

/// `/`, the user's home, on WSL a drive, its `Users` and the folder of a user there, and all that
/// hold one of these.
fn is_too_wide(path: &Path, places: &Places) -> bool {
    if path.parent().is_none() || places.home.starts_with(path) {
        return true;
    }
    if !places.wsl {
        return false;
    }
    match on_drive(path) {
        // `/mnt` holds the drives.
        None => path == Path::new("/mnt"),
        Some(rest) => match rest[..] {
            [] => true,
            [first] | [first, _] => first.eq_ignore_ascii_case("Users"),
            _ => false,
        },
    }
}

/// The names below the root of a Windows drive, `/mnt/<letter>`.
fn on_drive(path: &Path) -> Option<Vec<&str>> {
    let below = path.strip_prefix("/mnt").ok()?.to_str()?;
    let mut names = below.split('/');
    let drive = names.next()?;
    let is_drive = drive.len() == 1 && drive.bytes().all(|b| b.is_ascii_alphabetic());
    is_drive.then(|| names.collect())
}

/// `~/Library`, a hidden folder directly in the home, any `AppData`, and all inside them. The
/// Windows home of a WSL user holds the same logins, and links such as `~/.aws` lead there.
fn is_private(path: &Path, places: &Places) -> bool {
    let in_home = path.strip_prefix(&places.home).ok();
    let first = in_home
        .and_then(|p| p.components().next())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_default();
    let windows_home = matches!(
        on_drive(path).as_deref(),
        Some([users, _, hidden, ..]) if users.eq_ignore_ascii_case("Users") && hidden.starts_with('.')
    );
    first == "Library"
        || (places.wsl && windows_home)
        || first.starts_with('.')
        || path
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("AppData"))
}

/// Whether the listed folders fit each other: no path of the list may run through a place that a
/// command can change. The work folder is part of the list.
pub fn check_overlaps(folders: &[Folder]) -> Result<(), Refused> {
    for (i, folder) in folders.iter().enumerate() {
        for (j, other) in folders.iter().enumerate() {
            let inside = folder.path.starts_with(&other.path);
            if i != j && inside && (other.access == Access::Write || folder.path == other.path) {
                let why = format!("is already covered by {}.", other.path.display());
                return Err(no_folder("already_covered", &folder.path, &why));
            }
        }
    }
    Ok(())
}

/// Host control needs a hub whose data is outside `readable`, the paths that every command can
/// read. Programs there do not count: reading them reveals nothing.
pub fn fixed_list_conflict(readable: &[PathBuf], places: &Places) -> Result<(), Refused> {
    let hit = places
        .hub_data
        .iter()
        .find_map(|data| Some((data, readable.iter().find(|r| overlap(data, r))?)));
    match hit {
        None => Ok(()),
        Some((data, open)) => Err(refuse(
            409,
            "protected_in_readable",
            format!(
                "{} holds data of the hub, but every command can read {}.",
                data.display(),
                open.display()
            ),
        )),
    }
}

/// Whether `text` can be shown to a person and run as shown.
pub fn check_command(text: &str) -> Result<(), Refused> {
    let length = text.chars().count();
    if text.trim().is_empty() || length > COMMAND_CHARS {
        let message = format!("A command has 1 to {COMMAND_CHARS} characters.");
        return Err(refuse(400, "command_length", message));
    }
    check_visible(text)
}

/// Refuses characters that make a text look different from what it is.
pub fn check_visible(text: &str) -> Result<(), Refused> {
    match text.chars().find(|c| looks_different(*c)) {
        None => Ok(()),
        Some(c) => Err(refuse(
            400,
            "hidden_character",
            format!(
                "It has the character U+{:04X}, which a person cannot see.",
                u32::from(c)
            ),
        )),
    }
}

/// Control characters other than newline and tab, characters without a shape, those that change
/// the direction of the text, and those that look like a plain space but are not.
fn looks_different(c: char) -> bool {
    if c == '\n' || c == '\t' {
        return false;
    }
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(u32::from(c),
            0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x2800 | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    fn linux() -> Places {
        Places {
            hub_data: paths(&["/home/me/.dtech-aidlc", "/repos/hub", "/srv/work/api"]),
            programs: paths(&["/usr/bin", "/usr/local/bin", "/home/me/tools/bin"]),
            closed: paths(&["/proc", "/dev", "/run", "/var/log", "/var/spool", "/tmp"]),
            home: "/home/me".into(),
            wsl: true,
        }
    }

    fn mac() -> Places {
        Places {
            hub_data: paths(&["/Users/me/.dtech-aidlc", "/Users/me/hub"]),
            programs: paths(&["/usr/bin", "/opt/homebrew/bin"]),
            closed: paths(&["/dev", "/tmp", "/private/tmp", "/private/var/log"]),
            home: "/Users/me".into(),
            wsl: false,
        }
    }

    fn code(result: Result<(), Refused>) -> &'static str {
        result.map_or_else(|e| e.code, |()| "ok")
    }

    /// The table of the spec: path, "Read", "Read and write".
    #[test]
    fn check_folder_follows_the_table() {
        const DATA: &str = "folder_hub_data";
        const CLOSED: &str = "folder_closed";
        const WIDE: &str = "folder_too_wide";
        const PRIVATE: &str = "folder_private";
        const PROGRAMS: &str = "folder_programs";
        let linux_cases = [
            // Allowed.
            ("/home/me/projects/x", "ok", "ok"),
            ("/home/me/dtech-aidlc-files", "ok", "ok"),
            ("/srv/data", "ok", "ok"),
            ("/repos/other", "ok", "ok"),
            ("/repos/hub-2", "ok", "ok"),
            ("/var/tmp/x", "ok", "ok"),
            ("/mnt/c/Users/Me/Documents", "ok", "ok"),
            ("/mnt/d/data", "ok", "ok"),
            ("/mnt/disk", "ok", "ok"),
            ("/home/me/x/.hidden", "ok", "ok"),
            // Hub data: it, what holds it, what is inside.
            ("/repos/hub", DATA, DATA),
            ("/repos", DATA, DATA),
            ("/repos/hub/.dtech-aidlc/intents", DATA, DATA),
            ("/srv/work", DATA, DATA),
            ("/srv/work/api/src", DATA, DATA),
            ("/home/me/.dtech-aidlc", DATA, DATA),
            ("/", DATA, DATA),
            ("/home", DATA, DATA),
            ("/home/me", DATA, DATA),
            // Closed system folders.
            ("/proc/1", CLOSED, CLOSED),
            ("/dev", CLOSED, CLOSED),
            ("/run/user/1000", CLOSED, CLOSED),
            ("/var", CLOSED, CLOSED),
            ("/var/log/journal", CLOSED, CLOSED),
            ("/tmp/x", CLOSED, CLOSED),
            // Settings and logins.
            ("/home/me/.ssh", PRIVATE, PRIVATE),
            ("/home/me/.config/gh", PRIVATE, PRIVATE),
            ("/mnt/c/Users/Me/AppData/Local", PRIVATE, PRIVATE),
            ("/mnt/c/Users/Me/.aws", PRIVATE, PRIVATE),
            // Windows drives.
            ("/mnt", WIDE, WIDE),
            ("/mnt/c", WIDE, WIDE),
            ("/mnt/c/Users", WIDE, WIDE),
            ("/mnt/c/users/Me", WIDE, WIDE),
            // Programs and settings of the system.
            ("/usr/local/bin", "ok", PROGRAMS),
            ("/usr", "ok", PROGRAMS),
            ("/home/me/tools", "ok", PROGRAMS),
            ("/home/me/tools/bin/x", "ok", PROGRAMS),
            ("/etc/nginx", "ok", PROGRAMS),
            ("/etc", "ok", PROGRAMS),
            // Not a resolved path.
            ("projects/x", "folder_not_full", "folder_not_full"),
            (
                "/srv/data/../../repos/hub",
                "folder_not_full",
                "folder_not_full",
            ),
        ];
        let mac_cases = [
            ("/Users/me/projects", "ok", "ok"),
            ("/Users/other/x", "ok", "ok"),
            ("/Users/me/hub/x", DATA, DATA),
            ("/Users", DATA, DATA),
            ("/Users/me/Library/Keychains", PRIVATE, PRIVATE),
            ("/private", CLOSED, CLOSED),
            ("/private/tmp/x", CLOSED, CLOSED),
            ("/opt/homebrew", "ok", PROGRAMS),
            // Only on WSL.
            ("/mnt/c", "ok", "ok"),
        ];
        let all = linux_cases
            .map(|c| (linux(), c))
            .into_iter()
            .chain(mac_cases.map(|c| (mac(), c)));
        for (places, (path, read, write)) in all {
            let of = |access| code(check_folder(Path::new(path), access, &places));
            assert_eq!(of(Access::Read), read, "{path} read");
            assert_eq!(of(Access::Write), write, "{path} write");
        }
    }

    /// Without hub data below them, the home and what holds it are still too wide.
    #[test]
    fn check_folder_home_without_hub_data_is_too_wide() {
        let places = Places {
            hub_data: vec![],
            closed: vec![],
            ..linux()
        };
        for path in ["/", "/home", "/home/me"] {
            let got = code(check_folder(Path::new(path), Access::Read, &places));
            assert_eq!(got, "folder_too_wide", "{path}");
        }
    }

    #[test]
    fn check_overlaps_refuses_a_folder_below_a_writable_one() {
        let list = |items: &[(&str, Access)]| -> Vec<Folder> {
            items
                .iter()
                .map(|(path, access)| Folder {
                    path: path.into(),
                    access: *access,
                })
                .collect()
        };
        let (r, w) = (Access::Read, Access::Write);
        for (folders, expected) in [
            (list(&[("/a", w), ("/b", w), ("/ab", r)]), "ok"),
            (list(&[("/a", r), ("/a/b", r)]), "ok"),
            (list(&[("/a", r), ("/a/b", w)]), "ok"),
            (list(&[("/a", w), ("/a/b", r)]), "already_covered"),
            (list(&[("/a/b", w), ("/a", w)]), "already_covered"),
            (list(&[("/a", r), ("/a", r)]), "already_covered"),
            (list(&[("/a", r), ("/a", w)]), "already_covered"),
        ] {
            assert_eq!(code(check_overlaps(&folders)), expected, "{folders:?}");
        }
    }

    #[test]
    fn fixed_list_conflict_names_the_hub_data() {
        let readable = paths(&["/usr/share", "/usr/bin", "/etc/fonts"]);
        let with = |data: &str| Places {
            hub_data: paths(&["/data", data]),
            ..linux()
        };
        for data in ["/usr/share", "/usr/share/hub", "/usr", "/"] {
            let e = fixed_list_conflict(&readable, &with(data)).unwrap_err();
            assert_eq!(e.code, "protected_in_readable");
            assert!(e.message.starts_with(&format!("{data} ")), "{}", e.message);
        }
        // The programs of the hub in `/usr/local/bin` or `/usr/bin` do not count.
        assert_eq!(fixed_list_conflict(&readable, &with("/repos/hub")), Ok(()));
    }

    #[test]
    fn check_command_length() {
        assert_eq!(check_command(&"é".repeat(8_000)), Ok(()));
        assert_eq!(code(check_command(&"e".repeat(8_001))), "command_length");
        for empty in ["", " \n\t"] {
            assert_eq!(code(check_command(empty)), "command_length");
        }
    }

    #[test]
    fn check_command_refuses_what_a_person_cannot_see() {
        for fine in [
            "df -h . | tee disk.txt",
            "a\n\tb",
            "echo 'Xin chào — 日本 🙂'",
        ] {
            assert_eq!(check_command(fine), Ok(()), "{fine}");
        }
        let hidden = [
            '\0',
            '\r',
            '\u{1b}',
            '\u{7f}',
            '\u{85}',
            '\u{a0}',
            '\u{ad}',
            '\u{34f}',
            '\u{61c}',
            '\u{115f}',
            '\u{180e}',
            '\u{200b}',
            '\u{200d}',
            '\u{200f}',
            '\u{2028}',
            '\u{202e}',
            '\u{2066}',
            '\u{2800}',
            '\u{3000}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{e0041}',
        ];
        for c in hidden {
            let e = check_command(&format!("rm a{c}b")).unwrap_err();
            assert_eq!((e.status, e.code), (400, "hidden_character"), "{c:?}");
            let name = format!("U+{:04X}", u32::from(c));
            assert!(e.message.contains(&name), "{}", e.message);
        }
    }
}

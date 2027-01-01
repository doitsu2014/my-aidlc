//! Host control: whether the Assistant may propose commands for the hub's machine, and which
//! folders these commands may use. The rules only compare resolved paths and text. The setting is
//! off until a person turns it on: no row in the database means off.

use crate::ask::{refuse, Refused};
use crate::audit::{self, Via};
use crate::{db, home, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// The folder in the user's home that every command can write.
pub const WORK_FOLDER: &str = "dtech-aidlc-files";
pub const COMMAND_CHARS: usize = 8_000;
/// The longest a command may take, in seconds, and what it gets when nobody says more.
pub const LONGEST_S: u64 = 1_800;
pub const USUAL_S: u64 = 120;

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
    /// The settings of the system: `/etc`, and where it leads.
    pub settings: Vec<PathBuf>,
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
    if access == Access::Write && (meets(&places.programs) || meets(&places.settings)) {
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

/// Where a command starts: a listed folder or one below it. Only the text is compared, because a
/// command could have changed what is there; the folder is entered inside the sandbox.
pub fn check_start(folder: &Path, folders: &[Folder]) -> Result<(), Refused> {
    let plain = folder
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if plain && folders.iter().any(|f| folder.starts_with(&f.path)) {
        return Ok(());
    }
    let list: Vec<_> = folders
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    let why = format!(
        "is not one of the folders for commands: {}.",
        list.join(", ")
    );
    Err(refuse(
        409,
        "folder_not_listed",
        format!("{} {why}", folder.display()),
    ))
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

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
        }
    }

    pub fn parse(text: &str) -> Option<Access> {
        [Access::Read, Access::Write]
            .into_iter()
            .find(|a| a.as_str() == text)
    }
}

impl Folder {
    pub fn to_json(&self) -> Value {
        json!({"path": self.path, "access": self.access.as_str()})
    }

    /// Reads what [`Folder::to_json`] wrote.
    pub fn from_json(v: &Value) -> Option<Folder> {
        Some(Folder {
            path: v["path"].as_str()?.into(),
            access: Access::parse(v["access"].as_str()?)?,
        })
    }
}

impl Places {
    /// The places of this machine, for the hub home `home` and the environment `env` of the hub.
    pub fn of(home: &Path, env: &[(String, String)]) -> Result<Places, Refused> {
        let get = |name: &str| {
            env.iter()
                .find(|(n, v)| n == name && !v.is_empty())
                .map(|(_, v)| PathBuf::from(v))
        };
        let mut hub_data = vec![home.to_path_buf()];
        hub_data.extend(get("DTECH_AIDLC_SECRET_DIR"));
        hub_data.extend(
            home::roots(home)
                .map_err(unavailable)?
                .into_iter()
                .map(|r| r.path),
        );
        let mut programs: Vec<PathBuf> =
            get("PATH").iter().flat_map(std::env::split_paths).collect();
        let found = ["claude", "gh", "git"].map(|name| {
            let folder = programs.iter().find(|p| p.join(name).is_file())?;
            Some(folder.join(name))
        });
        let chosen = [
            get("DTECH_AIDLC_CLAUDE"),
            get("DTECH_AIDLC_GH"),
            std::env::current_exe().ok(),
        ];
        for program in found.into_iter().chain(chosen).flatten() {
            // Where it is, and where a link to it leads.
            for path in resolved(&[program]) {
                programs.extend(path.parent().map(Path::to_path_buf));
            }
        }
        programs.retain(|p| p.is_absolute());
        let closed: &[&str] = if cfg!(target_os = "macos") {
            &[
                "/dev",
                "/tmp",
                "/var/run",
                "/var/log",
                "/var/spool",
                "/private/tmp",
                "/private/var/run",
                "/private/var/log",
                "/private/var/spool",
            ]
        } else {
            &["/proc", "/dev", "/run", "/var/log", "/var/spool", "/tmp"]
        };
        let user_home = get("HOME").ok_or_else(|| unavailable("the hub has no HOME"))?;
        Ok(Places {
            hub_data: resolved(&hub_data),
            programs: resolved(&programs),
            closed: resolved(&closed.iter().map(PathBuf::from).collect::<Vec<_>>()),
            settings: system_settings(),
            home: user_home.canonicalize().map_err(unavailable)?,
            wsl: Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists()
                || Path::new("/run/WSL").exists(),
        })
    }

    pub fn work_folder(&self) -> PathBuf {
        self.home.join(WORK_FOLDER)
    }
}

/// On macOS `/etc` is a link into `/private`.
fn system_settings() -> Vec<PathBuf> {
    resolved(&["/etc".into()])
}

/// Each path as it is and, when a link is on the way, where it leads.
fn resolved(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = Vec::new();
    for path in paths {
        for p in [Some(path.clone()), path.canonicalize().ok()]
            .into_iter()
            .flatten()
        {
            if !all.contains(&p) {
                all.push(p);
            }
        }
    }
    all
}

/// The choice of the hub's owner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub on: bool,
    /// The folders a person listed. The work folder is not among them.
    pub folders: Vec<Folder>,
}

impl Setting {
    /// The folders of a command: the work folder first, then the listed ones.
    pub fn all_folders(&self, places: &Places) -> Vec<Folder> {
        self.with_work(places.work_folder())
    }

    /// [`Setting::all_folders`] for a known work folder.
    pub fn with_work(&self, path: PathBuf) -> Vec<Folder> {
        let access = Access::Write;
        let work = Folder { path, access };
        std::iter::once(work)
            .chain(self.folders.iter().cloned())
            .collect()
    }
}

fn unavailable(e: impl std::fmt::Display) -> Refused {
    refuse(500, "host_control_unavailable", e.to_string())
}

/// The setting of `hub`. No row means off.
pub fn load(hub: &Path) -> Result<Setting, Refused> {
    load_in(&db::open_default().map_err(unavailable)?, hub)
}

/// [`load`] on an open connection, such as a transaction.
pub(crate) fn load_in(c: &Connection, hub: &Path) -> Result<Setting, Refused> {
    let row: Option<(bool, String)> = c
        .query_row(
            "SELECT is_on, folders FROM host_control WHERE hub = ?1",
            [db::key(hub)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(unavailable)?;
    let Some((on, folders)) = row else {
        return Ok(Setting::default());
    };
    let folders: Vec<Value> = serde_json::from_str(&folders).map_err(unavailable)?;
    let folders: Option<Vec<Folder>> = folders.iter().map(Folder::from_json).collect();
    Ok(Setting {
        on,
        folders: folders.ok_or_else(|| unavailable("the list of folders cannot be read"))?,
    })
}

/// The setting of `hub`, refused when it is off.
pub(crate) fn require_on(c: &Connection, hub: &Path) -> Result<Setting, Refused> {
    let setting = load_in(c, hub)?;
    if !setting.on {
        return Err(is_off());
    }
    Ok(setting)
}

pub(crate) fn is_off() -> Refused {
    refuse(
        409,
        "host_control_off",
        "Host control is off. A person can turn it on in Settings.",
    )
}

/// Turns host control on for the person `by`. The caller has checked the protection. Creates the
/// work folder.
#[cfg(unix)]
pub fn turn_on(hub: &Path, places: &Places, by: &str, now_ms: i64) -> Result<(), Refused> {
    make_work_folder(places)?;
    change(hub, by, now_ms, |s| s.on = true)
}

pub fn turn_off(hub: &Path, by: &str, now_ms: i64) -> Result<(), Refused> {
    change(hub, by, now_ms, |s| s.on = false)
}

/// Replaces the listed folders. Each is resolved first, so a link cannot hide where it leads.
pub fn set_folders(
    hub: &Path,
    folders: &[Folder],
    places: &Places,
    by: &str,
    now_ms: i64,
) -> Result<(), Refused> {
    let mut list = Vec::new();
    for folder in folders {
        let path = folder.path.canonicalize().ok().filter(|p| p.is_dir());
        let path = path.ok_or_else(|| {
            let why = "is not a folder the hub can open.";
            no_folder("folder_missing", &folder.path, why)
        })?;
        // The page and the audit show the path as text.
        let text = path
            .to_str()
            .ok_or_else(|| no_folder("folder_name", &path, "has a name that is not text."))?;
        check_visible(text)?;
        check_folder(&path, folder.access, places)?;
        list.push(Folder {
            path,
            access: folder.access,
        });
    }
    let setting = Setting {
        on: false,
        folders: list,
    };
    check_overlaps(&setting.all_folders(places))?;
    change(hub, by, now_ms, |s| s.folders = setting.folders)
}

/// Writes the setting and one audit line per change, all or nothing.
fn change(
    hub: &Path,
    by: &str,
    now_ms: i64,
    edit: impl FnOnce(&mut Setting),
) -> Result<(), Refused> {
    let mut c = db::open_default().map_err(unavailable)?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let old = load_in(&tx, hub)?;
    let mut new = old.clone();
    edit(&mut new);
    if new == old {
        return Ok(());
    }
    let list = |s: &Setting| s.folders.iter().map(Folder::to_json).collect::<Value>();
    let key = db::key(hub);
    tx.execute(
        "INSERT INTO host_control(hub, is_on, folders, \"by\", at_ms) VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(hub) DO UPDATE SET is_on = ?2, folders = ?3, \"by\" = ?4, at_ms = ?5",
        params![key, new.on, list(&new).to_string(), by, now_ms],
    )
    .map_err(unavailable)?;
    for (name, from, to) in [
        ("on", json!(old.on), json!(new.on)),
        ("folders", list(&old), list(&new)),
    ] {
        if from != to {
            let line = json!({"group": "host_control", "key": name, "old": from, "new": to,
                "actor": by, "via": Via::Board.as_str(), "at": util::iso(now_ms)});
            audit::append_in(&tx, &key, "settings", &line).map_err(unavailable)?;
        }
    }
    tx.commit().map_err(unavailable)
}

/// Creates the work folder, only for the user. A link or a file of that name is refused: a command
/// would write where it leads.
#[cfg(unix)]
pub(crate) fn make_work_folder(places: &Places) -> Result<(), Refused> {
    use std::os::unix::fs::DirBuilderExt;
    let path = places.work_folder();
    check_folder(&path, Access::Write, places)?;
    match std::fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(unavailable(format!("{}: {e}", path.display()))),
    }
    let meta = std::fs::symlink_metadata(&path).map_err(unavailable)?;
    if !meta.is_dir() {
        let why = "is a link or a file. Commands need a folder of that name: move it away.";
        return Err(refuse(
            409,
            "work_folder",
            format!("{} {why}", path.display()),
        ));
    }
    Ok(())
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
            settings: paths(&["/etc"]),
            home: "/home/me".into(),
            wsl: true,
        }
    }

    fn mac() -> Places {
        Places {
            hub_data: paths(&["/Users/me/.dtech-aidlc", "/Users/me/hub"]),
            programs: paths(&["/usr/bin", "/opt/homebrew/bin"]),
            closed: paths(&["/dev", "/tmp", "/private/tmp", "/private/var/log"]),
            settings: paths(&["/etc", "/private/etc"]),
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
            // Where `/etc` leads there.
            ("/private/etc", "ok", PROGRAMS),
            ("/private/etc/apache2", "ok", PROGRAMS),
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

    /// A hub of its own and a user home with nothing in it.
    fn fixture(name: &str) -> (PathBuf, Places) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-host-{name}-{}", util::uniq()));
        std::fs::create_dir_all(d.join("hub")).unwrap();
        std::fs::create_dir_all(d.join("me")).unwrap();
        let d = d.canonicalize().unwrap();
        let places = Places {
            hub_data: vec![d.join("hub")],
            settings: system_settings(),
            home: d.join("me"),
            ..Places::default()
        };
        (d.join("hub"), places)
    }

    fn audit_lines(hub: &Path) -> Vec<Value> {
        audit::lines(audit::Scope::Hub(hub), "settings").unwrap()
    }

    /// AC2, AC15: off without a row; each choice is stored with its audit line.
    #[test]
    fn setting_is_off_until_a_person_turns_it_on() {
        use std::os::unix::fs::PermissionsExt;
        let (hub, places) = fixture("on");
        assert_eq!(load(&hub), Ok(Setting::default()));

        turn_on(&hub, &places, "ana", 1).unwrap();

        assert!(load(&hub).unwrap().on, "each load opens the file again");
        let mode = places
            .work_folder()
            .metadata()
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        turn_on(&hub, &places, "ana", 2).unwrap();
        turn_off(&hub, "bo", 3).unwrap();
        assert!(!load(&hub).unwrap().on);
        let lines = audit_lines(&hub);
        let seen: Vec<_> = lines
            .iter()
            .map(|l| (&l["group"], &l["key"], &l["new"], &l["actor"]))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    &json!("host_control"),
                    &json!("on"),
                    &json!(true),
                    &json!("ana")
                ),
                (
                    &json!("host_control"),
                    &json!("on"),
                    &json!(false),
                    &json!("bo")
                ),
            ]
        );
    }

    #[test]
    fn setting_without_an_audit_line_is_not_changed() {
        let (hub, places) = fixture("audit");
        let c = db::open_default().unwrap();
        c.execute_batch(&format!(
            "CREATE TRIGGER \"no-{0}\" BEFORE INSERT ON audit WHEN NEW.scope = '{0}'
             BEGIN SELECT RAISE(ABORT, 'no audit'); END;",
            db::key(&hub)
        ))
        .unwrap();

        let refused = turn_on(&hub, &places, "ana", 1).unwrap_err();

        c.execute_batch(&format!("DROP TRIGGER \"no-{}\";", db::key(&hub)))
            .unwrap();
        assert_eq!(refused.status, 500);
        assert_eq!(load(&hub), Ok(Setting::default()));
    }

    #[test]
    fn work_folder_that_is_a_link_or_a_file_is_refused() {
        let (hub, places) = fixture("link");
        std::os::unix::fs::symlink(&hub, places.work_folder()).unwrap();
        let of = || turn_on(&hub, &places, "ana", 1).map_err(|e| e.code);
        assert_eq!(of(), Err("work_folder"));
        std::fs::remove_file(places.work_folder()).unwrap();
        std::fs::write(places.work_folder(), "").unwrap();
        assert_eq!(of(), Err("work_folder"));
        assert!(!load(&hub).unwrap().on);
    }

    /// AC11: a listed folder is stored as what it leads to, and refused by where it leads.
    #[test]
    fn folders_are_resolved_before_they_are_checked() {
        let (hub, places) = fixture("folders");
        let data = places.home.join("data");
        std::fs::create_dir(&data).unwrap();
        let link = |name: &str, to: &Path| {
            let path = places.home.join(name);
            std::os::unix::fs::symlink(to, &path).unwrap();
            path
        };
        let set = |path: PathBuf, access| {
            set_folders(&hub, &[Folder { path, access }], &places, "ana", 1).map_err(|e| e.code)
        };
        assert_eq!(set(link("a", &data), Access::Write), Ok(()));
        let stored = [Folder {
            path: data.clone(),
            access: Access::Write,
        }];
        assert_eq!(load(&hub).unwrap().folders, stored);
        assert_eq!(set(link("b", &hub), Access::Read), Err("folder_hub_data"));
        assert_eq!(
            set(link("c", Path::new("/etc")), Access::Write),
            Err("folder_programs")
        );
        assert_eq!(
            set(places.home.join("none"), Access::Read),
            Err("folder_missing")
        );
        let hidden = places.home.join("a\u{202e}b");
        std::fs::create_dir(&hidden).unwrap();
        assert_eq!(set(hidden, Access::Read), Err("hidden_character"));
        let below_work = places.work_folder().join("x");
        std::fs::create_dir_all(&below_work).unwrap();
        assert_eq!(set(below_work, Access::Read), Err("already_covered"));
        assert_eq!(
            load(&hub).unwrap().folders,
            stored,
            "a refusal changes nothing"
        );
    }

    #[test]
    fn places_hold_the_hub_the_programs_and_what_links_lead_to() {
        let (hub, places) = fixture("places");
        let root = places.home.parent().unwrap();
        let machine = root.join("machine");
        home::register(&machine, &hub, true).unwrap();
        let bin = root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(root.join("me/gh-real"), "").unwrap();
        std::os::unix::fs::symlink(root.join("me/gh-real"), bin.join("gh")).unwrap();
        let env = [
            ("HOME", places.home.clone()),
            ("PATH", bin.clone()),
            ("DTECH_AIDLC_SECRET_DIR", root.join("secrets")),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_str().unwrap().to_owned()));

        let got = Places::of(&machine, &env).unwrap();

        assert_eq!(got.home, places.home);
        for data in [&machine, &hub, &root.join("secrets")] {
            assert!(got.hub_data.contains(data), "{}", data.display());
        }
        for folder in [&bin, &places.home] {
            assert!(got.programs.contains(folder), "{}", folder.display());
        }
        assert!(Places::of(&machine, &env[1..]).is_err(), "no HOME");
    }
}

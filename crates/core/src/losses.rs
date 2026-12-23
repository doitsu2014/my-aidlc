//! Looking at a folder that may be deleted, without git and without changing it: what stands in it,
//! which other git repositories are inside, and a digest that changes when the content does.
//! Nothing here follows a link, and only regular files are opened.

use crate::util::Fingerprint;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// What stands at a path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Folder,
    /// Its size, and its modification time in nanoseconds since 1970.
    File(u64, i128),
    /// The text of the link.
    Link(Vec<u8>),
    /// A FIFO, a socket or a device.
    Special(&'static str),
}

/// Everything in a folder at any depth, by its path inside the folder with `/` separators.
#[derive(Debug, Default)]
pub(crate) struct Walk {
    pub entries: BTreeMap<Vec<u8>, Kind>,
    /// What could not be read.
    pub unreadable: Vec<Vec<u8>>,
}

/// The bytes of a path or a name.
fn bytes_of(text: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStrExt::as_bytes(text).to_vec();
    #[cfg(not(unix))]
    text.to_string_lossy().replace('\\', "/").into_bytes()
}

fn kind_of(path: &Path) -> std::io::Result<Kind> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok(if meta.is_symlink() {
        Kind::Link(bytes_of(std::fs::read_link(path)?.as_os_str()))
    } else if meta.is_dir() {
        Kind::Folder
    } else if meta.is_file() {
        Kind::File(meta.len(), meta.modified().map_or(0, nanoseconds))
    } else {
        Kind::Special(special(&meta))
    })
}

fn nanoseconds(t: SystemTime) -> i128 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

#[cfg(unix)]
fn special(meta: &std::fs::Metadata) -> &'static str {
    use std::os::unix::fs::FileTypeExt;
    let t = meta.file_type();
    if t.is_fifo() {
        "fifo"
    } else if t.is_socket() {
        "socket"
    } else {
        "device"
    }
}

#[cfg(not(unix))]
fn special(_: &std::fs::Metadata) -> &'static str {
    "special"
}

/// Looks at everything below `folder`. An entry that cannot be read is a finding, not an error.
pub(crate) fn walk(folder: &Path) -> Walk {
    let mut out = Walk::default();
    // A link or a file in place of the folder is all there is.
    match kind_of(folder) {
        Ok(Kind::Folder) => {}
        Ok(kind) => {
            out.entries.insert(Vec::new(), kind);
            return out;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(_) => {
            out.unreadable.push(Vec::new());
            return out;
        }
    }
    let mut folders = vec![(folder.to_path_buf(), Vec::new())];
    while let Some((dir, at)) = folders.pop() {
        let entries = std::fs::read_dir(&dir).and_then(|d| d.collect::<Result<Vec<_>, _>>());
        let Ok(entries) = entries else {
            out.unreadable.push(at);
            continue;
        };
        for e in entries {
            let mut path = at.clone();
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend(bytes_of(&e.file_name()));
            match kind_of(&e.path()) {
                Ok(kind) => {
                    if kind == Kind::Folder {
                        folders.push((e.path(), path.clone()));
                    }
                    out.entries.insert(path, kind);
                }
                Err(_) => out.unreadable.push(path),
            }
        }
    }
    out.unreadable.sort();
    out
}

impl Walk {
    /// Adds the path and kind of every entry, with size and time of a file and the text of a link.
    pub fn digest(&self, f: &mut Fingerprint) {
        for (path, kind) in &self.entries {
            f.part(path);
            match kind {
                Kind::Folder => f.part(b"folder"),
                Kind::File(size, time) => {
                    f.part(b"file");
                    f.part(&size.to_le_bytes());
                    f.part(&time.to_le_bytes());
                }
                Kind::Link(target) => {
                    f.part(b"link");
                    f.part(target);
                }
                Kind::Special(name) => f.part(name.as_bytes()),
            }
        }
        for path in &self.unreadable {
            f.part(path);
            f.part(b"unreadable");
        }
    }

    /// The topmost folder of each git repository below the top that is not in `known` (nested
    /// worktrees and submodules): one with a `.git` entry, whether that works or not, or one laid
    /// out as git lays out a bare clone. `git status` shows such a repo as one line at most.
    pub fn inner_repos(&self, known: &[Vec<u8>]) -> Vec<Vec<u8>> {
        let is_folder = |path: &[u8], name: &str| {
            let at = [path, b"/", name.as_bytes()].concat();
            matches!(self.entries.get(&at), Some(Kind::Folder | Kind::Link(_)))
        };
        let mut found: Vec<Vec<u8>> = Vec::new();
        for path in self.entries.keys() {
            let Some(slash) = path.iter().rposition(|b| *b == b'/') else {
                continue;
            };
            let (parent, name) = (&path[..slash], &path[slash + 1..]);
            // The inside of a `.git` folder looks like a bare clone; its parent is the repo.
            let is_bare = || {
                name == b"HEAD"
                    && parent != b".git"
                    && !parent.ends_with(b"/.git")
                    && is_folder(parent, "objects")
                    && is_folder(parent, "refs")
            };
            if (name == b".git" || is_bare()) && !known.iter().any(|k| k == parent) {
                found.push(parent.to_vec());
            }
        }
        found.sort();
        found.dedup();
        let all = found.clone();
        found.retain(|p| !all.iter().any(|q| q != p && is_at_or_below(p, q)));
        found
    }
}

/// Whether `path` is `top` or inside it; both with `/` separators.
pub(crate) fn is_at_or_below(path: &[u8], top: &[u8]) -> bool {
    path.strip_prefix(top)
        .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

/// Adds what stands at `path`: the content of a regular file, the text of a link, the type of
/// anything else. A FIFO, socket or device is never opened.
pub(crate) fn digest_file(path: &Path, f: &mut Fingerprint) -> std::io::Result<()> {
    let kind = match kind_of(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            f.part(b"absent");
            return Ok(());
        }
        kind => kind?,
    };
    match kind {
        Kind::Folder => f.part(b"folder"),
        Kind::Link(target) => {
            f.part(b"link");
            f.part(&target);
        }
        Kind::Special(name) => f.part(name.as_bytes()),
        Kind::File(size, _) => {
            f.part(b"file");
            f.part(&size.to_le_bytes());
            let mut file = open_regular(path)?;
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                f.update(&buffer[..n]);
            }
        }
    }
    Ok(())
}

/// `O_NOFOLLOW | O_NONBLOCK`; the values differ between systems, and there is no `libc` here. On a
/// system that is not listed only the comparison in [`open_regular`] guards.
#[cfg(unix)]
const OPEN_FLAGS: i32 = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    0o400_000 | 0o4_000
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    0o100_000 | 0o4_000
} else if cfg!(target_os = "macos") {
    0x0100 | 0x0004
} else {
    0
};

/// Opens a regular file without following a link and without waiting, also when something else
/// took its place since it was looked at.
#[cfg(unix)]
fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let seen = std::fs::symlink_metadata(path)?;
    if !seen.is_file() {
        return Err(std::io::Error::other("it is not a file any more"));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_FLAGS)
        .open(path)?;
    let opened = file.metadata()?;
    if (opened.dev(), opened.ino()) != (seen.dev(), seen.ino()) {
        return Err(std::io::Error::other("it changed while it was opened"));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use crate::worktree::tests::{sh, tmp};
    use std::path::PathBuf;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn digest(path: &Path) -> String {
        let mut f = Fingerprint::default();
        digest_file(path, &mut f).unwrap();
        f.finish()
    }

    #[cfg(unix)]
    fn walk_digest(path: &Path) -> String {
        let mut f = Fingerprint::default();
        walk(path).digest(&mut f);
        f.finish()
    }

    fn repos(dir: &Path, known: &[&str]) -> Vec<String> {
        let known: Vec<Vec<u8>> = known.iter().map(|k| k.as_bytes().to_vec()).collect();
        let found = walk(dir).inner_repos(&known);
        found
            .iter()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect()
    }

    #[cfg(unix)]
    pub(crate) fn fifo(path: &Path) {
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
    }

    /// AC41
    #[cfg(unix)]
    #[test]
    fn walk_of_links_and_a_fifo_ends_and_stays_inside() {
        use std::os::unix::fs::symlink;
        let dir = tmp("walk");
        let (inside, outside) = (dir.join("in"), dir.join("out"));
        write(outside.join("secret.txt"), "secret");
        write(inside.join("sub/file"), "x");
        symlink(&outside, inside.join("link")).unwrap();
        symlink(outside.join("secret.txt"), inside.join("file-link")).unwrap();
        symlink("..", inside.join("sub/parent")).unwrap();
        fifo(&inside.join("pipe"));
        let found = walk(&inside);
        let paths: Vec<String> = found
            .entries
            .keys()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        assert_eq!(
            paths,
            ["file-link", "link", "pipe", "sub", "sub/file", "sub/parent"]
        );
        assert_eq!(found.entries[&b"pipe"[..]], Kind::Special("fifo"));
        assert_eq!(
            found.entries[&b"sub/parent"[..]],
            Kind::Link(b"..".to_vec())
        );
        assert!(found.unreadable.is_empty());
        // The content behind a link is not part of a digest; its text is.
        let before = (digest(&inside.join("file-link")), walk_digest(&inside));
        write(outside.join("secret.txt"), "another secret");
        assert_eq!(
            before,
            (digest(&inside.join("file-link")), walk_digest(&inside))
        );
        std::fs::remove_file(inside.join("file-link")).unwrap();
        symlink(outside.join("other"), inside.join("file-link")).unwrap();
        assert_ne!(before.0, digest(&inside.join("file-link")));
        assert_ne!(before.1, walk_digest(&inside));
        digest(&inside.join("pipe"));
        // A link in place of the folder is not followed either.
        symlink(&outside, dir.join("top")).unwrap();
        let top = walk(&dir.join("top")).entries;
        assert_eq!(top.len(), 1);
        assert!(matches!(top[&b""[..]], Kind::Link(_)));
    }

    #[cfg(unix)]
    #[test]
    fn walk_of_a_sealed_folder_names_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("walk-sealed");
        write(dir.join("a/sealed/file"), "x");
        let sealed = dir.join("a/sealed");
        let mode = |m| std::fs::set_permissions(&sealed, PermissionsExt::from_mode(m)).unwrap();
        mode(0o000);
        let skipped = std::fs::read_dir(&sealed).is_ok();
        let found = walk(&dir).unreadable;
        mode(0o755);
        if skipped {
            eprintln!("skipped: this user may read a sealed folder (root)");
            return;
        }
        assert_eq!(found, [b"a/sealed".to_vec()]);
    }

    #[test]
    fn digest_file_changes_with_the_content() {
        let dir = tmp("digest");
        let file = dir.join("f");
        write(file.clone(), "one");
        let one = digest(&file);
        assert_eq!(one, digest(&file));
        write(file.clone(), "two");
        assert_ne!(one, digest(&file));
        std::fs::remove_file(&file).unwrap();
        assert_ne!(one, digest(&file));
        // More than one buffer.
        let long = "x".repeat(200_000);
        write(file.clone(), &long);
        let before = digest(&file);
        write(file.clone(), &format!("{}y", &long[1..]));
        assert_ne!(before, digest(&file));
    }

    #[test]
    fn inner_repos_finds_every_kind() {
        let dir = tmp("inner");
        let source = dir.join("source");
        std::fs::create_dir_all(&source).unwrap();
        sh(&source, &["init", "-q"]);
        sh(&source, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let source = util::git_path(&source).to_string_lossy().into_owned();
        let top = dir.join("top");
        write(top.join(".git"), "gitdir: elsewhere\n");
        write(top.join("src/HEAD"), "not a repo");
        std::fs::create_dir_all(top.join("made")).unwrap();
        sh(&top.join("made"), &["init", "-q"]);
        // Below another one: only the topmost is named.
        std::fs::create_dir_all(top.join("made/deep")).unwrap();
        sh(&top.join("made/deep"), &["init", "-q"]);
        sh(&dir, &["clone", "-q", &source, "top/cloned"]);
        std::fs::create_dir_all(top.join("cache")).unwrap();
        sh(
            &dir,
            &["clone", "-q", "--bare", &source, "top/cache/bare.git"],
        );
        sh(
            &dir,
            &["clone", "-q", "--mirror", &source, "top/cache/mirror"],
        );
        write(top.join("broken/.git"), "nothing useful");
        write(top.join("nested/.git"), "gitdir: somewhere\n");
        assert_eq!(
            repos(&top, &["nested"]),
            ["broken", "cache/bare.git", "cache/mirror", "cloned", "made"]
        );
        // A known repo with its own `.git` folder is not named either.
        assert_eq!(
            repos(
                &top,
                &["nested", "cloned", "made", "broken", "cache/mirror"]
            ),
            ["cache/bare.git", "made/deep"]
        );
    }

    #[test]
    fn at_or_below_compares_whole_names() {
        assert!(is_at_or_below(b"a/b", b"a") && is_at_or_below(b"a", b"a"));
        assert!(!is_at_or_below(b"ab", b"a") && !is_at_or_below(b"a", b"a/b"));
    }
}

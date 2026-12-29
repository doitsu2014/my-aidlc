//! Gets the programs of a release. Nothing of an archive is used before it matches its SHA-256
//! sum, and nothing is unpacked by path: the system `tar` lists the archive, and only when that
//! is exactly the four known files is each program read from it and written by us.

use super::kind::PROGRAMS;
use super::source::ReleaseSource;
use super::{Version, SUMS};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAX_ARCHIVE: u64 = 200 * 1024 * 1024;
const MAX_SUMS: u64 = 64 * 1024;
const MAX_PROGRAM: u64 = 300 * 1024 * 1024;
/// The file of an archive that is not a program.
const LICENSE: &str = "LICENSE";
const WRONG_FILES: &str = "The download does not hold exactly the expected files.";

/// The downloaded files of a release, not checked yet.
pub struct Download {
    archive: PathBuf,
    /// The name of the archive in the release.
    name: String,
    sums: PathBuf,
}

/// Downloads the archive `name` and the sums of `version` into `folder`.
pub fn download(
    source: &dyn ReleaseSource,
    version: Version,
    name: &str,
    folder: &Path,
) -> Result<Download, String> {
    let found = Download {
        archive: folder.join("archive"),
        name: name.to_owned(),
        sums: folder.join("sums"),
    };
    source.download(version, SUMS, &found.sums, MAX_SUMS)?;
    source.download(version, name, &found.archive, MAX_ARCHIVE)?;
    Ok(found)
}

impl Download {
    /// Checks the archive and writes its three programs into `folder`.
    pub fn unpack(&self, folder: &Path) -> Result<(), String> {
        let sums = std::fs::read_to_string(&self.sums)
            .map_err(|_| "The list of checksums cannot be read.")?;
        let expected = sum_of(&sums, &self.name)
            .ok_or_else(|| format!("The list of checksums does not name {} once.", self.name))?;
        // One open file for the sum, the list and the programs, so all three see the same bytes.
        let mut archive = File::open(&self.archive).map_err(|e| self.unreadable(&e))?;
        if sha256(&mut archive).map_err(|e| self.unreadable(&e))? != expected {
            return Err("The download does not match its checksum.".into());
        }
        let tar = Tar { archive: &archive };
        check_list(&tar.list("-tzf")?, &tar.list("-tvzf")?)?;
        PROGRAMS
            .iter()
            .try_for_each(|program| tar.write(program, &folder.join(program), MAX_PROGRAM))
    }

    fn unreadable(&self, e: &std::io::Error) -> String {
        format!("The download cannot be read: {e}.")
    }
}

/// The sum of `name` in the text of `sha256sum`. `None` unless it is there exactly once.
fn sum_of(sums: &str, name: &str) -> Option<String> {
    let mut found = sums.lines().filter_map(|line| {
        let (sum, file) = line.split_once(' ')?;
        // A star instead of the second space marks a file read as binary.
        let file = file.strip_prefix([' ', '*'])?;
        let is_sum = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        (file == name && is_sum).then(|| sum.to_ascii_lowercase())
    });
    found.next().filter(|_| found.next().is_none())
}

fn sha256(file: &mut File) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part)? {
            0 => return Ok(crate::util::hex(&hash.finalize())),
            n => hash.update(&part[..n]),
        }
    }
}

/// Whether the two lists of `tar` name each of the four files once, all as plain files. GNU tar
/// and bsdtar write a line of the long list differently, but both start it with the type and end
/// it with the name, and mark a link after the name.
fn check_list(names: &str, long: &str) -> Result<(), String> {
    let names: Vec<&str> = names.lines().collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    let mut expected = PROGRAMS.to_vec();
    expected.push(LICENSE);
    expected.sort_unstable();
    let is_plain = |(line, name): (&str, &&str)| {
        line.starts_with('-')
            && line.ends_with(&format!(" {name}"))
            && !line.contains(" link to ")
            && !line.contains(" -> ")
    };
    let all_plain = long.lines().count() == names.len() && long.lines().zip(&names).all(is_plain);
    if sorted == expected && all_plain {
        Ok(())
    } else {
        Err(WRONG_FILES.into())
    }
}

/// The system `tar`, which reads the archive from its input: a path with a colon would be
/// another machine for GNU tar.
struct Tar<'a> {
    archive: &'a File,
}

impl Tar<'_> {
    fn command(&self, mode: &str) -> Result<Command, String> {
        use std::io::Seek;
        let mut archive = self.archive;
        archive
            .rewind()
            .map_err(|e| format!("The download cannot be read: {e}."))?;
        let input = archive
            .try_clone()
            .map_err(|e| format!("The download cannot be read: {e}."))?;
        let mut tar = Command::new("tar");
        // Without the user's settings, such as `TAR_OPTIONS`.
        tar.env_clear()
            .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
            .env("LC_ALL", "C")
            .args([mode, "-"])
            .stdin(input)
            .stderr(Stdio::null());
        Ok(tar)
    }

    fn list(&self, mode: &str) -> Result<String, String> {
        const MAX_LIST: u64 = 64 * 1024;
        let mut child = self
            .command(mode)?
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("tar cannot be started: {e}."))?;
        let mut text = String::new();
        let read = match child.stdout.take() {
            Some(out) => out.take(MAX_LIST).read_to_string(&mut text),
            None => Ok(0),
        };
        // `tar` ends at its next write when the list was too long: its output is closed now.
        let ended = child.wait();
        match (read, ended) {
            (Ok(_), Ok(status)) if status.success() => Ok(text),
            _ => Err("The download is not a complete archive.".into()),
        }
    }

    /// Writes the file `name` of the archive to the new file `to`, at most `max` bytes.
    fn write(&self, name: &str, to: &Path, max: u64) -> Result<(), String> {
        let mut child = self
            .command("-xzOf")?
            .arg(name)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("tar cannot be started: {e}."))?;
        let failed = |e: std::io::Error| format!("{name} cannot be written: {e}.");
        let copied = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(to)
            .and_then(|mut file| {
                let out = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
                let n = std::io::copy(&mut out.take(max + 1), &mut file)?;
                file.sync_all()?;
                Ok(n)
            });
        drop(child.stdout.take());
        let ended = child.wait().map_err(failed)?;
        match copied.map_err(failed)? {
            0 => Err(format!("{name} is empty in the download.")),
            n if n > max => Err(format!("{name} is too large in the download.")),
            _ if ended.success() => Ok(()),
            _ => Err(format!("{name} cannot be read from the download.")),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::update::source::Release;
    use crate::update::tests::{home, version};

    const NAME: &str = "dtech-aidlc-2.44.0-here.tar.gz";

    /// Hands out the files of a folder.
    pub(crate) struct Folder(pub(crate) PathBuf);

    impl ReleaseSource for Folder {
        fn latest(&self) -> Result<Release, String> {
            Err("not asked".into())
        }

        fn download(&self, _: Version, file: &str, to: &Path, _: u64) -> Result<(), String> {
            let copied = std::fs::copy(self.0.join(file), to);
            copied.map(drop).map_err(|e| e.to_string())
        }
    }

    fn sh(dir: &Path, script: &str) {
        let done = Command::new("sh")
            .args(["-ec", script])
            .current_dir(dir)
            .status();
        assert!(done.unwrap().success(), "{script}");
    }

    /// A folder with the four files and what `prepare` does with them, packed as `pack` says.
    fn release(name: &str, prepare: &str, pack: &str) -> PathBuf {
        let dir = home(name);
        sh(
            &dir,
            &format!(
                "for p in dtech-aidlc dtech-aidlc-mcp dtech-aidlc-web LICENSE; do echo \"new $p\" > $p; done
                 {prepare}
                 tar -czf {NAME} {pack}
                 (sha256sum {NAME} 2>/dev/null || shasum -a 256 {NAME}) > SHA256SUMS"
            ),
        );
        dir
    }

    const ALL: &str = "dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp LICENSE";

    /// Fetches the release in `dir`; the folder of the programs and what came out.
    fn fetch(dir: &Path) -> (PathBuf, Result<(), String>) {
        let (files, programs) = (dir.join("files"), dir.join("programs"));
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(&programs).unwrap();
        let source = Folder(dir.to_owned());
        let fetched = download(&source, version("2.44.0"), NAME, &files)
            .and_then(|found| found.unpack(&programs));
        (programs, fetched)
    }

    fn refused(dir: &Path) -> String {
        let (programs, fetched) = fetch(dir);
        let reason = fetched.unwrap_err();
        assert_eq!(std::fs::read_dir(programs).unwrap().count(), 0, "{reason}");
        reason
    }

    #[test]
    fn unpack_writes_the_three_programs() {
        use std::os::unix::fs::PermissionsExt;
        let (programs, fetched) = fetch(&release("fetch", "", ALL));
        fetched.unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&programs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, PROGRAMS);
        for program in PROGRAMS {
            let path = programs.join(program);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                format!("new {program}\n")
            );
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o700, 0o700);
        }
    }

    #[test]
    fn unpack_refuses_a_changed_or_short_file() {
        let dir = release("changed", "", ALL);
        let archive = dir.join(NAME);
        let good = std::fs::read(&archive).unwrap();
        let mut changed = good.clone();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        for bytes in [&changed[..], &good[..good.len() - 1], &[]] {
            std::fs::write(&archive, bytes).unwrap();
            assert_eq!(refused(&dir), "The download does not match its checksum.");
            std::fs::remove_dir_all(dir.join("files")).unwrap();
        }
    }

    #[test]
    fn unpack_refuses_sums_without_the_file() {
        let dir = release("sums", "", ALL);
        let good = std::fs::read_to_string(dir.join(SUMS)).unwrap();
        let twice = format!("{good}{good}");
        for sums in ["", &good.replace("here", "there"), &good[1..], &twice] {
            std::fs::write(dir.join(SUMS), sums).unwrap();
            assert!(refused(&dir).contains("does not name"), "{sums}");
            std::fs::remove_dir_all(dir.join("files")).unwrap();
        }
    }

    #[test]
    fn unpack_refuses_other_files() {
        let cases = [
            ("extra", "echo x > extra", format!("{ALL} extra")),
            ("missing", "", "dtech-aidlc dtech-aidlc-web LICENSE".into()),
            ("twice", "", format!("{ALL} dtech-aidlc-web")),
            (
                "symlink",
                "ln -sf /bin/true dtech-aidlc-mcp",
                ALL.to_owned(),
            ),
            (
                "hard-link",
                "ln -f dtech-aidlc dtech-aidlc-mcp",
                ALL.to_owned(),
            ),
            (
                "folder",
                "rm dtech-aidlc-mcp; mkdir dtech-aidlc-mcp",
                ALL.to_owned(),
            ),
            (
                "pipe",
                "rm dtech-aidlc-mcp; mkfifo dtech-aidlc-mcp",
                ALL.to_owned(),
            ),
            (
                "outside",
                "",
                "-P dtech-aidlc dtech-aidlc-web LICENSE \"../$(basename \"$PWD\")/dtech-aidlc-mcp\"".into(),
            ),
            (
                "inside",
                "mkdir sub; mv dtech-aidlc-mcp sub",
                "dtech-aidlc dtech-aidlc-web LICENSE sub/dtech-aidlc-mcp".into(),
            ),
        ];
        for (name, prepare, pack) in cases {
            let dir = release(name, prepare, &pack);
            assert_eq!(refused(&dir), WRONG_FILES, "{name}");
        }
    }

    #[test]
    fn unpack_refuses_what_is_no_archive() {
        let dir = release("no-archive", "", ALL);
        sh(
            &dir,
            &format!("echo text > {NAME}; (sha256sum {NAME} 2>/dev/null || shasum -a 256 {NAME}) > SHA256SUMS"),
        );
        assert_eq!(refused(&dir), "The download is not a complete archive.");
    }

    #[test]
    fn write_stops_at_the_limit() {
        let dir = release("limit", "head -c 100000 /dev/zero > dtech-aidlc", ALL);
        let archive = File::open(dir.join(NAME)).unwrap();
        let tar = Tar { archive: &archive };
        let write = |to: &str, max| tar.write("dtech-aidlc", &dir.join(to), max);
        assert!(write("over", 99_999).unwrap_err().contains("too large"));
        write("fits", 100_000).unwrap();
    }

    /// Lines as bsdtar of macOS writes them; GNU tar is used by the tests above on Linux.
    #[test]
    fn check_list_reads_the_lines_of_bsdtar() {
        let names = "dtech-aidlc\ndtech-aidlc-web\ndtech-aidlc-mcp\nLICENSE\n";
        let line = |start: &str, end: &str| format!("{start}  0 0 0  12 Dec 29 16:00 {end}\n");
        let rest = [
            line("-rwxr-xr-x", "dtech-aidlc-web"),
            line("-rwxr-xr-x", "dtech-aidlc-mcp"),
            line("-rw-r--r--", "LICENSE"),
        ]
        .concat();
        let with = |first: String| check_list(names, &(first + &rest));
        assert_eq!(with(line("-rwxr-xr-x", "dtech-aidlc")), Ok(()));
        for first in [
            line("lrwxr-xr-x", "dtech-aidlc -> /bin/sh"),
            line("-rwxr-xr-x", "dtech-aidlc link to dtech-aidlc"),
            line("drwxr-xr-x", "dtech-aidlc"),
            String::new(),
        ] {
            assert!(with(first.clone()).is_err(), "{first}");
        }
    }

    /// Runs this test again in a namespace of its own, where it may mount a small disk.
    #[cfg(target_os = "linux")]
    #[test]
    fn unpack_on_a_full_disk_says_so() {
        const DISK: &str = "UPDATE_TEST_DISK";
        let test = "update::fetch::tests::unpack_on_a_full_disk_says_so";
        let Some(disk) = std::env::var_os(DISK).map(PathBuf::from) else {
            let disk = home("full-disk");
            let program = std::env::current_exe().unwrap();
            let ran = Command::new("unshare")
                .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
                .arg("mount -t tmpfs -o size=64k tmpfs \"$0\" && exec \"$@\"")
                .args([disk.as_os_str(), program.as_os_str()])
                .args([test, "--exact", "--nocapture"])
                .env(DISK, &disk)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&ran.stdout).into_owned()
                + &String::from_utf8_lossy(&ran.stderr);
            if said.contains("unshare: ") && std::env::var_os("HOST_CONTRACT").is_none() {
                eprintln!("skipped: no namespace here: {said}");
                return;
            }
            assert!(
                ran.status.success() && said.contains("disk was full"),
                "{said}"
            );
            return;
        };
        let dir = release("full", "head -c 200000 /dev/urandom > dtech-aidlc", ALL);
        let files = home("full-files");
        let source = Folder(dir);
        let found = download(&source, version("2.44.0"), NAME, &files).unwrap();

        let reason = found.unpack(&disk).unwrap_err();

        assert!(reason.contains("No space left"), "{reason}");
        println!("disk was full");
    }
}

//! Contract tests of `tidy`: a command cannot make the hub delete its own data.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::host_run::job::Task;
use dtech_aidlc_core::host_run::{supervise::Failure, tidy};
use host::{program, Fixture};
use std::collections::BTreeMap;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};

fn run_tidy(f: &Fixture) -> Result<(), Failure> {
    tidy::run(&program("host-supervise"), &f.job(Task::Tidy))
}

/// Everything in the fake hub home: name, mode, time of change, content.
fn home(f: &Fixture) -> BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)> {
    let entries = std::fs::read_dir(f.root.join("home")).unwrap();
    let mut all = BTreeMap::new();
    for path in entries.map(|e| e.unwrap().path()) {
        let m = std::fs::symlink_metadata(&path).unwrap();
        let content = std::fs::read(&path).unwrap();
        all.insert(path, (m.mode(), m.ctime(), m.ctime_nsec(), content));
    }
    all
}

fn assert_is_new(temporary: &Path) {
    let m = std::fs::symlink_metadata(temporary).unwrap();
    assert!(m.is_dir());
    assert_eq!(m.mode() & 0o7777, 0o700);
    assert_eq!(std::fs::read_dir(temporary).unwrap().count(), 0);
}

/// What a person would write without a thought. It is only here to prove the tests.
fn list_and_delete(folder: &Path) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list_and_delete(&path);
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    }
}

/// AC30.
#[test]
fn temporary_folder_that_is_a_link_to_the_hub_home_is_replaced() {
    let f = Fixture::new();
    let temporary = f.work().join(".tmp");
    std::fs::remove_dir(&temporary).unwrap();
    symlink(f.root.join("home"), &temporary).unwrap();
    let before = home(&f);

    assert_eq!(run_tidy(&f), Ok(()));

    assert_eq!(home(&f), before);
    assert_is_new(&temporary);

    std::fs::remove_dir(&temporary).unwrap();
    symlink(f.root.join("home"), &temporary).unwrap();
    list_and_delete(&temporary);
    assert!(home(&f).is_empty(), "the control destroys the fake home");
}

/// AC30, with what a command itself leaves.
#[test]
fn links_pipes_and_closed_folders_are_removed_and_not_followed() {
    let f = Fixture::new();
    let temporary = f.work().join(".tmp");
    let command = format!(
        "cd .tmp && ln -s {home} home && ln -s {home}/token token && mkfifo pipe && \
         mkdir -p a/b/c 'odd\nname' && ln -s {home} a/b/c/home && echo x > a/b/file && \
         ln -s /none broken && mkdir -m 000 closed && mkdir -p full/below && echo y > full/below/f \
         && python3 -c 'import os
for p in [\"full/below\", \"full\", \"a/b/c\"]:
    os.fchmod(os.open(p, os.O_RDONLY), 0)
' && echo made",
        home = f.root.join("home").display()
    );
    let before = home(&f);
    assert_eq!(f.run(&command).good(), "made\n");
    let mode = std::fs::metadata(temporary.join("full")).unwrap().mode();
    assert_eq!(mode & 0o7777, 0, "it is closed for its owner");

    assert_eq!(run_tidy(&f), Ok(()));

    assert_eq!(home(&f), before);
    assert_is_new(&temporary);
}

/// Deeper than a path can be (4096 bytes), and than one process can usually hold open folders (1024).
/// Not over 8192 bytes: in a container AppArmor most likely refuses to make more.
#[test]
fn deep_and_wide_trees_are_removed() {
    let f = Fixture::new();
    let command = "cd .tmp && python3 -c 'import os
for n in range(1000):
    os.makedirs(\"wide/%d/x\" % n)
for n in range(1100):
    os.mkdir(\"deeper\"); os.chdir(\"deeper\")
print(\"made\")'";
    assert_eq!(f.run(command).good(), "made\n");
    assert_eq!(run_tidy(&f), Ok(()));
    assert_is_new(&f.work().join(".tmp"));
}

#[test]
fn missing_folder_or_a_file_of_that_name_gives_a_new_folder() {
    let f = Fixture::new();
    let temporary = f.work().join(".tmp");
    std::fs::remove_dir(&temporary).unwrap();
    assert_eq!(run_tidy(&f), Ok(()));
    assert_is_new(&temporary);
    std::fs::remove_dir(&temporary).unwrap();
    std::fs::write(&temporary, "x").unwrap();
    assert_eq!(run_tidy(&f), Ok(()));
    assert_is_new(&temporary);
}

/// A mounted folder cannot be removed. The next action is refused with this.
#[test]
fn tidy_that_cannot_finish_says_so() {
    let f = Fixture::new();
    let mounted = f.work().join(".tmp/mounted");
    std::fs::create_dir(&mounted).unwrap();
    let inside = "mount --bind \"$0\" \"$1\" || exit 77; exec \"$2\" host-supervise";
    let mut supervisor = program("host-supervise");
    supervisor.path = "/usr/bin/unshare".into();
    supervisor.args = ["-Urm", "bash", "-c", inside]
        .map(Into::into)
        .into_iter()
        .chain([f.root.join("home").into(), mounted.clone().into()])
        .chain([host::BIN.into()])
        .collect();
    let failure = tidy::run(&supervisor, &f.job(Task::Tidy)).unwrap_err();
    if failure.check == "supervisor" {
        // Some systems refuse user namespaces; CI must not skip it there.
        assert!(std::env::var_os("HOST_CONTRACT").is_none(), "{failure:?}");
        return;
    }
    assert_eq!(failure.check, tidy::FAILED, "{failure:?}");
    assert_eq!(home(&f).len(), 3, "what is mounted there is out of reach");
}

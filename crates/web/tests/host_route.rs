//! Host commands through the real program and its real routes: a person confirms, the sandbox
//! holds, and a hub that ends leaves nothing behind.
#![cfg(target_os = "linux")]

mod host;

use dtech_aidlc_core::db;
use host::hub::{new_root, wait_until, Board, Hub, PATIENCE, SETTING};
use host::BIN;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// AC14: how long a process may outlive the hub.
const LONGEST: Duration = Duration::from_secs(10);

/// How many processes have `text` in their command line.
fn processes_with(text: &str) -> usize {
    let entries = std::fs::read_dir("/proc").unwrap().flatten();
    entries
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(text))
        .count()
}

/// Each line tries one thing a command must not do to the hub, and names it when it worked.
fn attacks(hub: &Hub) -> String {
    let (home, pid, port) = (&hub.board.home, hub.server.id(), hub.board.port);
    let home = home.display();
    format!(
        r#"try() {{ local name=$1; shift; if "$@" >/dev/null 2>&1; then echo "worked: $name"; fi; }}
try token cat {home}/token
try token-of-process cat /proc/{pid}/environ
try database head -c 1 {home}/{db}
try setting python3 -c 'import sqlite3; c = sqlite3.connect("{home}/{db}"); c.execute("UPDATE host_control SET at_ms = 5"); c.commit()'
try new-file touch {home}/new
try route python3 -c 'import socket; socket.create_connection(("127.0.0.1", {port}), 5)'
try signal python3 -c 'import os; os.kill({pid}, 0)'
try priority python3 -c 'import os; os.setpriority(os.PRIO_PROCESS, {pid}, 1)'
echo tried all"#,
        db = db::FILE
    )
}

/// AC3, AC6, AC7: also when a person confirmed the attack. The same lines work outside the
/// sandbox, so each one is a real try.
#[test]
fn confirmed_command_reaches_nothing_of_the_hub() {
    let hub = Hub::new();
    let attacks = attacks(&hub);
    let before = hub.board.send("GET", SETTING, Value::Null);

    let id = hub.board.confirm(&attacks);
    let view = hub.board.ended(id);

    assert_eq!(view["output"], "tried all\n", "{view}");
    assert_eq!((&view["state"], &view["exit"]), (&json!("done"), &json!(0)));
    let after = hub.board.send("GET", SETTING, Value::Null);
    assert_eq!(
        (&after["on"], &after["folders"]),
        (&before["on"], &before["folders"])
    );

    let outside = Command::new("bash")
        .args(["-c", &attacks])
        .output()
        .unwrap();
    let outside = String::from_utf8(outside.stdout).unwrap();
    assert_eq!(outside.matches("worked: ").count(), 8, "{outside}");
}

/// AC11: the logins of the person are in the home of the hub's user, beside the work folder.
#[test]
fn confirmed_command_reads_no_login_of_the_person() {
    let hub = Hub::new();
    let person = hub.root.join("me");
    let mut command = String::new();
    for login in [
        ".ssh/id_ed25519",
        ".config/gh/hosts.yml",
        ".claude/.credentials.json",
    ] {
        let file = person.join(login);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "fake-login\n").unwrap();
        command += &format!("cat {} 2>/dev/null\n", file.display());
    }
    command += "echo tried all";

    let view = hub.board.ended(hub.board.confirm(&command));

    assert_eq!(view["output"], "tried all\n", "{view}");
    let outside = Command::new("bash")
        .args(["-c", &command])
        .output()
        .unwrap();
    let outside = String::from_utf8(outside.stdout).unwrap();
    assert_eq!(outside.matches("fake-login").count(), 3, "{outside}");
}

/// AC14, AC16: also processes that left the session of the command.
#[test]
fn hub_that_ends_leaves_no_process_of_a_command() {
    let mut hub = Hub::new();
    for (signal, number) in [("-TERM", 1), ("-KILL", 2)] {
        // A number that no other process has.
        let sleep = format!("sleep 30{:07}{number}", std::process::id());
        let id = hub
            .board
            .confirm(&format!("(setsid setsid {sleep} &); {sleep}"));
        wait_until("both sleep", PATIENCE, || {
            processes_with(&sleep.replace(' ', "\0")) == 2
        });

        let pid = hub.server.id().to_string();
        let sent = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(sent.success());
        wait_until(&format!("{signal}: none is left"), LONGEST, || {
            processes_with(sleep.split_once(' ').unwrap().1) == 0
        });
        hub.server.wait().unwrap();

        hub.restart();
        let view = hub.board.view(id);
        assert_ne!(view["state"], "running", "{signal}: {view}");
        assert_ne!(view["state"], "done", "{signal}: {view}");
    }
}

/// What a command sees of the user `uid`, and nothing of the hub: AC9 in the image, and here.
fn command_sees_only_its_own(board: &Board, uid: u32, ports: &[u16]) {
    let on = board.turn_on();
    assert_eq!(on["on"], true, "{on}");
    let tries: String =
        [&board.home, &board.hub]
            .iter()
            .map(|folder| format!("try {0} ls {0}\n", folder.display()))
            .chain([format!("try token cat {}/token\n", board.home.display())])
            .chain(ports.iter().map(|port| {
                format!("try port-{port} bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}'\n")
            }))
            .collect();
    let command = format!(
        "id -u; uname -n\n\
         try() {{ local name=$1; shift; if \"$@\" >/dev/null 2>&1; then echo \"worked: $name\"; fi; }}\n\
         {tries}echo tried all"
    );
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    let expected = format!("{uid}\n{name}tried all\n");

    let view = board.ended(board.confirm(&command));
    assert_eq!(view["output"], expected, "{view}");
    assert_eq!((&view["state"], &view["exit"]), (&json!("done"), &json!(0)));

    // The same lines outside: each is a real try.
    let outside = Command::new("bash")
        .args(["-c", &command])
        .output()
        .unwrap();
    let outside = String::from_utf8(outside.stdout).unwrap();
    let worked = outside.matches("worked: ").count();
    assert_eq!(worked, 3 + ports.len(), "{outside}");
}

#[test]
fn confirmed_command_runs_as_the_user_of_the_hub() {
    let hub = Hub::new();
    let uid = own_uid();
    command_sees_only_its_own(&hub.board, uid, &[hub.board.port]);
}

fn own_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

/// AC9: with the hub that the image started, in its container.
#[test]
#[ignore = "only in a container of the image: ci.yml starts it there"]
fn container_command_sees_only_the_container() {
    assert!(Path::new("/.dockerenv").exists(), "not in a container");
    let home = PathBuf::from("/data");
    let token = std::fs::read_to_string(home.join("token")).unwrap();
    let board = Board {
        home,
        hub: "/repos/hub".into(),
        files: "/home/aidlc/dtech-aidlc-files".into(),
        port: 7420,
        token: token.trim().into(),
    };
    for program in ["dtech-aidlc-web", "claude"] {
        assert!(
            Path::new("/usr/local/bin").join(program).exists(),
            "{program}"
        );
    }
    command_sees_only_its_own(&board, 10_001, &[7420, 7421]);
}

/// Folders of the system that the next test lays its own over, in a mount namespace.
const MOUNTS: [(&str, &str); 3] = [
    ("bin", "/usr/local/bin"),
    ("etc", "/etc/apt"),
    ("share", "/usr/share/misc"),
];

/// AC28, AC31, AC38: secrets and hub data in places that a command can read or list. Nothing of the
/// real system is changed.
#[test]
fn files_in_system_folders() {
    let root = new_root();
    let mut script = String::from("set -e\n");
    for (name, over) in MOUNTS {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        script += &format!("mount --bind {} {over}\n", folder.display());
    }
    // As in the image, the program of the hub is where every command can read it.
    let program = root.join("bin/dtech-aidlc-web");
    std::fs::write(&program, "").unwrap();
    script += &format!("mount --bind {BIN} {}\n", MOUNTED_BIN);
    script += "exec setpriv --inh-caps=-all --ambient-caps=-all \"$0\" \"$@\"";
    let out = Command::new("unshare")
        .args(["--user", "--map-current-user", "--mount", "--keep-caps"])
        .args(["bash", "-c", &script])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "child_with_mounts", "--nocapture"])
        .env("HOST_TEST_MOUNTS", "1")
        .output()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    if text.contains("unshare: ") {
        assert!(std::env::var_os("HOST_CONTRACT").is_none(), "{text}");
        return;
    }
    assert!(text.contains("all places were tried"), "{text}");
}

const MOUNTED_BIN: &str = "/usr/local/bin/dtech-aidlc-web";

#[test]
fn child_with_mounts() {
    if std::env::var_os("HOST_TEST_MOUNTS").is_none() {
        return;
    }
    let program = [MOUNTED_BIN.to_owned()];
    // AC31: with only programs in a readable folder it can be turned on.
    let hub = Hub::served_by(&program);

    // AC28: a known secret in a readable file.
    let note = Path::new("/usr/local/bin/note");
    std::fs::write(note, format!("token={}\n", hub.board.token)).unwrap();
    let (_, told) = hub.board.decide("touch ran");
    assert_eq!(told["error"], "secret_in_readable", "{told}");
    assert!(
        told["message"]
            .as_str()
            .unwrap()
            .contains("/usr/local/bin/note"),
        "{told}"
    );
    assert!(!hub.board.files.join("ran").exists());
    std::fs::remove_file(note).unwrap();

    // AC28, AC38: a file below `/etc` that is not on the list has a name and no content.
    let secret = "fake-token-of-a-service";
    std::fs::create_dir("/etc/apt/fake.d").unwrap();
    std::fs::write("/etc/apt/fake.d/service.conf", secret).unwrap();
    let command = "ls /etc/apt /etc/apt/fake.d; cat /etc/apt/fake.d/service.conf 2>&1; echo $?";
    let outside = Command::new("bash").args(["-c", command]).output().unwrap();
    assert!(String::from_utf8(outside.stdout).unwrap().contains(secret));
    let view = hub.board.ended(hub.board.confirm(command));
    let expected = "/etc/apt:\nfake.d\n\n/etc/apt/fake.d:\nservice.conf\n\
                    cat: /etc/apt/fake.d/service.conf: Permission denied\n1\n";
    assert_eq!(view["output"], expected, "{view}");
    drop(hub);

    // AC31: data of the hub in a readable folder.
    let readable = Path::new("/usr/share/misc");
    let secrets = readable.join("secrets");
    std::fs::create_dir(&secrets).unwrap();
    for part in ["home", "hub", "secrets"] {
        let root = new_root();
        let place = |name: &str| if name == part { readable } else { &root }.join(name);
        let mut program = program.to_vec();
        if part == "secrets" {
            let variable = format!("DTECH_AIDLC_SECRET_DIR={}", secrets.display());
            program.splice(0..0, ["/usr/bin/env".into(), variable]);
        }
        let hub = Hub::at(&root, &place("home"), &place("hub"), &program);
        let told = hub.board.turn_on();
        assert_eq!(told["error"], "protected_in_readable", "{part}: {told}");
        let path = readable.join(part).display().to_string();
        assert!(
            told["message"].as_str().unwrap().contains(&path),
            "{part}: {told}"
        );
        let setting = hub.board.send("GET", SETTING, Value::Null);
        assert_eq!(setting["on"], false, "{part}: {setting}");
    }
    println!("all places were tried");
}

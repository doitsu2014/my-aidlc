use super::fake::Fake;
use super::*;
use crate::audit::{self, Scope};
use crate::host_control::Access;
use crate::{assistant, home};
use std::sync::atomic::{AtomicI64, Ordering};

const TOKEN_TEXT: &str = "the hub knows this";

/// A hub with host control on, a fake system and a chat. Not in `/tmp`, which is closed.
struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    chat: String,
    fake: Fake,
    host: Arc<Host>,
}

impl Fixture {
    fn new() -> Fixture {
        let root = PathBuf::from(format!("/var/tmp/aidlc-h-run-{}", util::uniq()));
        std::fs::create_dir_all(root.join("me")).unwrap();
        crate::hub::init(&root.join("home"), &root.join("hub"), Some("Hub")).unwrap();
        home::token_or_create(&root.join("home")).unwrap();
        let hub = root.join("hub").canonicalize().unwrap();
        let chat = assistant::new_chat(&hub, "Chat", 1).unwrap();
        let fake = Fake::default();
        let host = Fixture::host(&root, &fake);
        host.turn_on("ann").unwrap();
        fake.set(|s| s.calls.clear());
        Fixture {
            root,
            hub,
            chat,
            fake,
            host,
        }
    }

    /// The hub as a new process would open it.
    fn host(root: &Path, fake: &Fake) -> Arc<Host> {
        let env = [
            ("HOME", root.join("me")),
            ("PATH", "/usr/bin".into()),
            ("DTECH_AIDLC_FAKE_KEYCHAIN", root.join("keychain")),
        ];
        let env = env.map(|(k, v)| (k.to_owned(), v.to_str().unwrap().to_owned()));
        let (hub, home) = (root.join("hub").canonicalize().unwrap(), root.join("home"));
        Arc::new(Host::new(&hub, &home, &env, 9, Box::new(fake.clone())))
    }

    fn work(&self) -> PathBuf {
        self.root.join("me").join(host_control::WORK_FOLDER)
    }

    /// Stands for an open proposal.
    fn proposal(&self, command: &str, limit_s: u64) -> Request {
        let c = db::open_default().unwrap();
        c.execute(
            "INSERT INTO assistant_actions(hub, chat, state, at_ms, json)
             VALUES(?1, ?2, 'open', 1, '{\"action\":{}}')",
            [db::key(&self.hub), self.chat.clone()],
        )
        .unwrap();
        Request {
            action: c.last_insert_rowid(),
            chat: self.chat.clone(),
            command: command.into(),
            folder: self.work(),
            limit_s,
        }
    }

    fn confirm(&self, request: &Request) -> Result<(), Refused> {
        self.host.start("ann", &|c| {
            claim(c, request)?;
            Ok(request.clone())
        })
    }

    /// Runs a command that tells these frames, and returns its view at the end.
    fn run(&self, limit_s: u64, frames: Vec<Frame>) -> Value {
        self.fake.set(|s| s.frames = frames);
        let request = self.proposal("echo a", limit_s);
        let _ = self.confirm(&request);
        self.ended(&request)
    }

    fn ended(&self, request: &Request) -> Value {
        self.until(|| !self.host.is_busy());
        self.host.view(request.action).unwrap()
    }

    fn until(&self, holds: impl Fn() -> bool) {
        let start = Instant::now();
        while !holds() {
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// State, error and result of the proposal, as an older hub reads them.
    fn stored(&self, request: &Request) -> (String, Value, Value) {
        let c = db::open_default().unwrap();
        let sql = "SELECT state, json FROM assistant_actions WHERE id = ?1";
        let (state, json): (String, String) = c
            .query_row(sql, [request.action], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        let v: Value = serde_json::from_str(&json).unwrap();
        (state, v["error"].clone(), v["result"].clone())
    }

    fn audit(&self) -> Vec<Value> {
        audit::lines(Scope::Hub(&self.hub), record::LOG).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn claim(c: &Connection, request: &Request) -> Result<(), Refused> {
    let sql = "UPDATE assistant_actions SET state = 'claimed' WHERE id = ?1 AND state = 'open'";
    match c.execute(sql, [request.action]).unwrap() {
        0 => Err(refuse(409, "not_open", "")),
        _ => Ok(()),
    }
}

fn says(text: &str) -> Frame {
    Frame::Output(text.as_bytes().to_vec())
}

fn ends(exit: i32) -> Frame {
    Frame::Ended { exit, left: false }
}

/// Spec section 4: the state in both tables, the sentence and no result, for every end.
#[test]
fn each_end_has_its_states_and_both_audit_lines() {
    let failed = |check: &str| Frame::Failed {
        check: check.into(),
        why: "a test".into(),
    };
    let f = Fixture::new();
    let cases = [
        (
            vec![Frame::Ready, says("a\n"), ends(3)],
            "done",
            "done",
            None,
        ),
        (
            vec![Frame::Ready],
            "timed_out",
            "failed",
            Some("Stopped at its time limit, after 1 second. What it had already changed stays."),
        ),
        (
            vec![failed("sockets")],
            "failed",
            "failed",
            Some("Nothing ran. sockets: a test"),
        ),
        (
            vec![ends(0)],
            "failed",
            "failed",
            Some("Nothing ran. The sandbox ended early."),
        ),
        (
            vec![Frame::Ready, says("a\n"), Frame::Lost],
            "interrupted",
            "claimed",
            None,
        ),
    ];
    for (n, (frames, state, proposal, error)) in cases.into_iter().enumerate() {
        let request = f.proposal("echo a", 1);
        f.fake.set(|s| s.frames = frames);
        let answer = f.confirm(&request);
        assert_eq!(answer.is_err(), state == "failed", "{state}: {answer:?}");
        let view = f.ended(&request);

        assert_eq!(view["state"], state, "{view}");
        assert_eq!(
            f.stored(&request),
            (proposal.into(), json!(error), Value::Null)
        );
        let audit = f.audit();
        assert_eq!(audit.len(), 2 * (n + 1));
        let (first, second) = (&audit[2 * n], &audit[2 * n + 1]);
        assert_eq!(first["event"], "confirmed");
        assert_eq!(second["event"], "finished");
        assert_eq!(second["outcome"], state);
        for (key, value) in [
            ("by", json!("ann")),
            ("command", json!("echo a")),
            ("proposal", json!(request.action)),
            ("limit_s", json!(1)),
        ] {
            assert_eq!((&first[key], &second[key]), (&value, &value), "{key}");
        }
    }
    let recent = f.host.recent(50);
    assert_eq!(recent.len(), 5);
    assert_eq!(recent[0]["outcome"], "interrupted");
}

#[test]
fn done_keeps_exit_code_and_output() {
    let f = Fixture::new();
    let view = f.run(5, vec![Frame::Ready, says("one\n"), says("two\n"), ends(3)]);
    assert_eq!(view["exit"], 3);
    assert_eq!(view["output"], "one\ntwo\n");
    assert_eq!(view["cut"], 0);
    // Before it and after it.
    assert_eq!(f.fake.calls(), ["tidy", "start echo a", "tidy"]);
}

/// AC12: more than the limit ends the command, and the text has its start and its end.
#[test]
fn endless_output_ends_the_command() {
    let f = Fixture::new();
    let block = "x".repeat(1023) + "\n";
    let mut frames = vec![Frame::Ready, says("first\n")];
    frames.extend((0..65).map(|_| says(&block.repeat(1024))));
    let view = f.run(60, frames);
    assert_eq!(view["state"], "output_limit", "{}", view["error"]);
    let text = view["output"].as_str().unwrap();
    assert!(text.starts_with("first\n") && text.len() < 300 * 1024);
    assert!(view["cut"].as_u64().unwrap() > 60 * 1024 * 1024);
}

#[test]
fn stop_ends_only_the_running_action() {
    let f = Fixture::new();
    let request = f.proposal("sleep 60", 60);
    f.fake.set(|s| s.frames = vec![Frame::Ready]);
    f.confirm(&request).unwrap();
    assert_eq!(
        f.host.stop(request.action + 1).unwrap_err().code,
        "not_running"
    );
    f.host.stop(request.action).unwrap();
    let view = f.ended(&request);
    assert_eq!(view["state"], "stopped");
    let why = view["error"].as_str().unwrap();
    assert!(
        why.starts_with("Stopped by a person after 0 seconds."),
        "{why}"
    );
    assert_eq!(f.host.stop(request.action).unwrap_err().code, "not_running");
}

#[test]
fn second_action_is_refused_and_stays_open() {
    let f = Fixture::new();
    f.fake.set(|s| s.frames = vec![Frame::Ready]);
    let (first, second) = (f.proposal("a", 60), f.proposal("b", 60));
    f.confirm(&first).unwrap();
    // Also another hub process of this machine.
    let other = Fixture::host(&f.root, &f.fake);
    let start = |host: &Arc<Host>| {
        let claimed = |c: &Connection| claim(c, &second).map(|()| second.clone());
        host.start("ann", &claimed).unwrap_err()
    };
    for host in [&f.host, &other] {
        let e = start(host);
        assert_eq!((e.status, e.code), (409, "host_busy"));
    }
    assert_eq!(f.stored(&second).0, "open");
    // It is not lost: the other process leaves it alone.
    other.recover().unwrap();
    assert_eq!(f.host.view(first.action).unwrap()["state"], "running");
    assert_eq!(f.fake.starts(), 1);
}

/// What the hub decides before the start: nothing runs, the answer has the reason, and both audit
/// lines are there.
#[test]
fn action_that_may_not_start_fails_with_the_reason() {
    let f = Fixture::new();
    let token = home::token(&f.root.join("home")).unwrap();
    let program = f.root.join("program");
    std::fs::write(&program, format!("X={token} # {TOKEN_TEXT}")).unwrap();
    let mut cases = vec![
        ("folder_not_listed", f.proposal("a", 1)),
        ("folder_not_listed", f.proposal("a", 1)),
        ("secret_in_command", f.proposal(&format!("echo {token}"), 1)),
        ("tidy_failed", f.proposal("a", 1)),
        ("crash_socket", f.proposal("a", 1)),
        ("secret_in_readable", f.proposal("a", 1)),
    ];
    cases[0].1.folder = f.root.join("other");
    cases[1].1.folder = f.work().join("../../home");
    for (code, request) in cases {
        f.fake.set(|s| {
            s.tidy_fails = code == "tidy_failed";
            s.not_available = (code == "crash_socket").then_some("crash_socket");
            s.searched = Vec::from_iter((code == "secret_in_readable").then(|| f.root.join("me")));
        });
        if code == "secret_in_readable" {
            std::fs::create_dir_all(f.root.join("me/a")).unwrap();
            std::os::unix::fs::symlink(&program, f.root.join("me/a/link")).unwrap();
        }
        let e = f.confirm(&request).unwrap_err();
        assert_eq!(e.code, code);
        let (state, error, _) = f.stored(&request);
        assert_eq!(state, "failed", "{code}");
        assert!(
            error.as_str().unwrap().starts_with("Nothing ran. "),
            "{error}"
        );
        assert_eq!(f.audit().last().unwrap()["reason"], code);
        if code == "secret_in_readable" {
            assert!(e.message.contains("me/a/link"), "{}", e.message);
        }
    }
    assert_eq!(f.fake.starts(), 0);
}

/// AC11: a folder that a link took the place of.
#[test]
fn replaced_folder_starts_nothing() {
    let f = Fixture::new();
    std::fs::remove_dir_all(f.work()).unwrap();
    std::os::unix::fs::symlink(f.root.join("home"), f.work()).unwrap();
    let e = f.confirm(&f.proposal("a", 1)).unwrap_err();
    assert_eq!(e.code, "folder_changed", "{}", e.message);
    assert_eq!(f.fake.starts(), 0);
}

/// AC15: no audit line, no process.
#[test]
fn action_without_an_audit_line_does_not_run() {
    let f = Fixture::new();
    let c = db::open_default().unwrap();
    let key = db::key(&f.hub);
    // Only for this hub: the tests share the database.
    let trigger = format!("no_audit_{}", util::uniq().replace('-', "_"));
    c.execute_batch(&format!(
        "CREATE TRIGGER \"{trigger}\" BEFORE INSERT ON audit
         WHEN NEW.scope = '{key}' AND NEW.log = 'host'
         BEGIN SELECT RAISE(ABORT, 'no space'); END"
    ))
    .unwrap();
    let request = f.proposal("a", 1);
    let e = f.confirm(&request);
    c.execute_batch(&format!("DROP TRIGGER \"{trigger}\""))
        .unwrap();
    assert_eq!(e.unwrap_err().status, 500);
    assert_eq!(f.stored(&request).0, "open");
    assert_eq!(f.fake.starts(), 0);
    assert!(!f.host.is_busy());
}

#[test]
fn off_or_changed_setting_starts_nothing() {
    let f = Fixture::new();
    let request = f.proposal("a", 1);
    // The folders change while the start is prepared.
    let folder = f.root.join("me/more");
    std::fs::create_dir(&folder).unwrap();
    let asked = AtomicI64::new(0);
    let e = f.host.start("ann", &|c| {
        claim(c, &request)?;
        if asked.fetch_add(1, Ordering::SeqCst) == 1 {
            let folders = json!([Folder {
                path: folder.clone(),
                access: Access::Read
            }
            .to_json()]);
            c.execute(
                "UPDATE host_control SET folders = ?2 WHERE hub = ?1",
                [db::key(&f.hub), folders.to_string()],
            )
            .unwrap();
        }
        Ok(request.clone())
    });
    assert_eq!(e.unwrap_err().code, "changed");
    f.host.turn_off("ann").unwrap();
    f.fake.set(|s| s.calls.clear());
    let e = f.confirm(&request).unwrap_err();
    assert_eq!((e.status, e.code), (409, "host_control_off"));
    assert_eq!(f.fake.calls(), Vec::<String>::new());
    assert_eq!(f.stored(&request).0, "open");
}

#[test]
fn turning_off_stops_the_command() {
    let f = Fixture::new();
    f.fake.set(|s| s.frames = vec![Frame::Ready]);
    let request = f.proposal("a", 60);
    f.confirm(&request).unwrap();
    f.host.turn_off("ann").unwrap();
    let view = f.ended(&request);
    assert_eq!(view["state"], "stopped");
    assert!(view["error"].as_str().unwrap().contains("was turned off"));
}

/// AC29: the marker is swept; with survivors nothing starts until a check ended them.
#[test]
fn lost_supervisor_is_swept_and_survivors_block() {
    let f = Fixture::new();
    f.fake.set(|s| s.survivors = true);
    let view = f.run(60, vec![Frame::Ready, says("so far\n"), Frame::Lost]);
    assert_eq!(view["state"], "interrupted");
    assert_eq!(view["reason"], "supervisor_lost");
    assert_eq!(view["output"], "so far\n");
    assert!(f.fake.calls().contains(&"sweep 4711".to_owned()));

    let next = f.proposal("a", 1);
    let e = f.confirm(&next).unwrap_err();
    assert_eq!((e.status, e.code), (503, "processes_left"));
    assert_eq!(f.host.check().unwrap_err().code, "processes_left");
    f.fake.set(|s| {
        s.survivors = false;
        s.frames = vec![Frame::Ready, ends(0)];
    });
    f.host.check().unwrap();
    f.confirm(&next).unwrap();
    assert_eq!(f.ended(&next)["state"], "done");
}

/// AC29: hub and supervisor died; the next hub ends the processes before it writes the end.
#[test]
fn recover_sweeps_and_writes_the_end() {
    let f = Fixture::new();
    let request = f.proposal("a", 60);
    let mut c = db::open_default().unwrap();
    let tx = db::immediate(&mut c).unwrap();
    claim(&tx, &request).unwrap();
    record::begin(&tx, &f.hub, &request, "ann", 99).unwrap();
    tx.commit().unwrap();
    record::store(&f.hub, request.action, "so far", 0);

    let next = Fixture::host(&f.root, &f.fake);
    next.recover().unwrap();

    assert_eq!(f.fake.calls(), ["sweep 99"]);
    let view = next.view(request.action).unwrap();
    assert_eq!(view["state"], "interrupted");
    assert_eq!(
        (&view["reason"], &view["output"]),
        (&json!("hub_stopped"), &json!("so far"))
    );
    assert_eq!(f.stored(&request).0, "claimed");
    assert_eq!(f.audit().last().unwrap()["outcome"], "interrupted");
    // Only once.
    next.recover().unwrap();
    assert_eq!(f.audit().len(), 2);
}

#[test]
fn recover_deletes_outputs_without_a_chat() {
    let f = Fixture::new();
    f.fake.set(|s| s.frames = vec![Frame::Ready, ends(0)]);
    let request = f.proposal("a", 5);
    f.confirm(&request).unwrap();
    f.ended(&request);
    let c = db::open_default().unwrap();
    // As version 2.42.1 deletes a chat.
    for sql in [
        "DELETE FROM assistant_chats WHERE id = ?1",
        "DELETE FROM assistant_actions WHERE chat = ?1",
    ] {
        c.execute(sql, [&f.chat]).unwrap();
    }
    assert!(f.host.view(request.action).is_ok());
    f.host.recover().unwrap();
    assert_eq!(f.host.view(request.action).unwrap_err().status, 404);
    assert_eq!(f.audit().len(), 2);
}

#[test]
fn shutdown_ends_the_command_and_starts_no_other() {
    let f = Fixture::new();
    f.fake.set(|s| s.frames = vec![Frame::Ready]);
    let request = f.proposal("a", 60);
    f.confirm(&request).unwrap();
    f.host.shutdown();
    assert!(!f.host.is_busy());
    let view = f.host.view(request.action).unwrap();
    assert_eq!(
        (&view["state"], &view["reason"]),
        (&json!("interrupted"), &json!("hub_stopped"))
    );
    assert_eq!(f.confirm(&f.proposal("b", 1)).unwrap_err().code, "stopping");
}

/// AC13: also while it runs.
#[test]
fn secrets_are_masked_in_the_running_output_and_at_the_end() {
    let f = Fixture::new();
    let token = home::token(&f.root.join("home")).unwrap();
    f.fake.set(|s| s.frames = vec![Frame::Ready]);
    let request = f.proposal("cat x", 60);
    f.confirm(&request).unwrap();
    let (a, b) = token.split_at(9);
    f.fake.tell(says(&format!("a {a}")));
    f.fake.tell(says(&format!("{b} b\n{}", "x\n".repeat(400))));
    let output = || f.host.view(request.action).unwrap()["output"].to_string();
    f.until(|| output().contains("a "));
    assert!(!output().contains(a), "{}", output());
    f.fake.tell(ends(0));
    f.ended(&request);
    assert!(!output().contains(a) && output().contains(" b"));
}

/// AC10: a failed check leaves it off.
#[test]
fn turning_on_needs_every_check() {
    let f = Fixture::new();
    f.host.turn_off("ann").unwrap();
    f.fake.set(|s| s.check_fails = true);
    let e = f.host.turn_on("ann").unwrap_err();
    assert_eq!((e.status, e.code), (503, "sandbox_failed"));
    assert!(e.message.contains("sockets"), "{}", e.message);
    assert_eq!(f.host.settings().unwrap()["on"], false);
    f.fake.set(|s| s.not_available = Some("admin_user"));
    assert_eq!(f.host.turn_on("ann").unwrap_err().code, "admin_user");
    let settings = f.host.settings().unwrap();
    assert_eq!(
        (&settings["on"], &settings["available"]),
        (&json!(false), &json!(false))
    );
}

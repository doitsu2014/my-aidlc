#![cfg(unix)]
//! The hold of an update against the real runner and the real Assistant (AC24): running work
//! refuses the update, and an update holds new work. All tests of this file share one machine
//! database of their own, one after another, because the hold counts for the whole machine.
mod common;

use dtech_aidlc_core::assistant::{self, MessageState, Role};
use dtech_aidlc_core::assistant_run::{Replies, Setup};
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::runner::{self, Run};
use dtech_aidlc_core::runner_loop::Runner;
use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::update::hold::Hold;
use dtech_aidlc_core::{db, hub, intent, util};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const HOLD_MS: i64 = 15 * 60 * 1000;

/// A session that runs until its file `stop` is there.
const FAKE: &str =
    "#!/bin/sh\necho x >> __DIR__/calls\nwhile [ ! -e __DIR__/stop ]; do sleep 0.05; done\n";

/// The machine of one test: a home without hubs, and folders for them.
struct Machine {
    dir: PathBuf,
    home: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Machine {
    fn new() -> Machine {
        static HOME: OnceLock<PathBuf> = OnceLock::new();
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let home = HOME
            .get_or_init(|| {
                let home = common::tmp();
                std::env::set_var("DTECH_AIDLC_HOME", &home);
                home
            })
            .clone();
        let c = db::open(&home).unwrap();
        c.execute_batch("DELETE FROM roots; DELETE FROM app; DELETE FROM assistant_messages;")
            .unwrap();
        Machine {
            dir: common::tmp(),
            home,
            _alone: alone,
        }
    }

    fn hub(&self, name: &str) -> PathBuf {
        let hub = self.dir.join(name);
        hub::init(&self.home, &hub, Some(name)).unwrap();
        hub.canonicalize().unwrap()
    }

    fn runner(&self, hub: &Path) -> Runner {
        let claude = self.dir.join("claude");
        std::fs::write(
            &claude,
            FAKE.replace("__DIR__", &self.dir.display().to_string()),
        )
        .unwrap();
        let made = Command::new("chmod").arg("755").arg(&claude).status();
        assert!(made.unwrap().success());
        let tools = Tools {
            claude,
            gh: self.dir.join("missing-gh"),
            github_url: "file:///missing/".into(),
        };
        let env = [
            ("PATH", "/usr/bin:/bin".to_owned()),
            ("HOME", self.dir.display().to_string()),
            ("DTECH_AIDLC_HOME", self.home.display().to_string()),
            (
                "DTECH_AIDLC_FAKE_KEYCHAIN",
                self.dir.join("keychain").display().to_string(),
            ),
        ];
        let env = env.map(|(k, v)| (k.to_owned(), v)).to_vec();
        Runner::new(hub.to_owned(), self.home.clone(), tools, env)
    }

    fn take(&self, now_ms: i64) -> Result<Hold, (u16, &'static str, String)> {
        Hold::take(&self.home, now_ms).map_err(|r| (r.status, r.code, r.message))
    }

    /// The refusal of an update; there must be no hold after it.
    fn refused(&self) -> (u16, &'static str, String) {
        let now = util::now_ms();
        let refused = self.take(now).err().expect("the update is refused");
        let c = db::open(&self.home).unwrap();
        assert!(!dtech_aidlc_core::update::hold::is_held(&c, now).unwrap());
        refused
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.dir.join("calls")).map_or(0, |t| t.lines().count())
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("stop"), "");
    }
}

fn queue(hub: &Path, title: &str) -> String {
    let id = intent::start(hub, "cli", title, None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    runner::enqueue(hub, &id, 1).unwrap();
    id
}

fn set(hub: &Path, id: &str, f: impl FnOnce(&mut Run)) {
    let changed = runner::update(hub, id, |cur| -> Result<Run, ()> {
        let mut run = cur.unwrap();
        f(&mut run);
        Ok(run)
    });
    changed.unwrap().unwrap();
}

fn state(hub: &Path, id: &str) -> String {
    runner::load(hub, id).unwrap().unwrap().state
}

#[test]
fn update_is_refused_while_a_session_runs_in_any_registered_hub() {
    let m = Machine::new();
    let (own, other) = (m.hub("own"), m.hub("other"));
    for hub in [&own, &other] {
        let id = queue(hub, "Export report");
        let mut runner = m.runner(hub);
        runner.tick(util::now_ms());
        assert_eq!(state(hub, &id), "running");

        let (status, code, message) = m.refused();

        assert_eq!((status, code), (409, "session_running"));
        assert!(message.contains("\"Export report\" (plan)"), "{message}");
        runner.shutdown();
        m.take(util::now_ms()).unwrap();
    }
}

#[test]
fn update_is_refused_while_a_paused_or_blocked_session_has_a_process() {
    let m = Machine::new();
    let hub = m.hub("hub");
    let id = queue(&hub, "Slow one");
    let mut runner = m.runner(&hub);
    runner.tick(util::now_ms());

    runner::pause(&hub, &id, util::now_ms()).unwrap();
    assert_eq!(m.refused().1, "session_running", "paused");

    set(&hub, &id, |r| r.state = "blocked".into());
    let (_, code, message) = m.refused();
    assert_eq!(code, "session_running", "blocked");
    assert!(message.contains("still has a process"), "{message}");

    runner.shutdown();
    m.take(util::now_ms()).unwrap();
}

#[test]
fn update_is_refused_while_a_reply_is_written() {
    let m = Machine::new();
    let hub = m.hub("hub");
    let now = util::now_ms();
    let chat = assistant::new_chat(&hub, "Chat", now).unwrap();
    let add = |at_ms| {
        assistant::add_message(
            &hub,
            &chat,
            Role::Assistant,
            MessageState::Writing,
            "",
            at_ms,
        )
        .unwrap()
    };
    let left_by_a_crash = now - 3_600_000;
    add(left_by_a_crash);
    m.take(now).unwrap();

    let reply = add(now);
    assert_eq!(m.refused().1, "assistant_busy");

    assistant::write_message(&hub, reply, MessageState::Done, "Hello").unwrap();
    m.take(now).unwrap();
}

#[test]
fn session_waits_until_the_hold_is_removed_or_has_ended() {
    let m = Machine::new();
    let hub = m.hub("hub");
    let id = queue(&hub, "Waiting one");
    let mut runner = m.runner(&hub);
    let now = util::now_ms();
    let hold = m.take(now).unwrap();

    runner.tick(now);

    let run = runner::load(&hub, &id).unwrap().unwrap();
    assert_eq!((run.state.as_str(), run.spawns), ("queued", 0));
    assert!(run.reason.unwrap().contains("update"));
    assert_eq!(m.calls(), 0);
    runner.tick(now + HOLD_MS);
    assert_eq!(state(&hub, &id), "running", "the hold has ended");
    runner.shutdown();

    let next = queue(&hub, "Next one");
    runner.tick(now + 1);
    assert_eq!(state(&hub, &next), "queued");
    drop(hold);
    runner.tick(now + 2);
    assert_eq!(state(&hub, &next), "running", "the hold is removed");
    runner.shutdown();
}

#[test]
fn reply_waits_until_the_hold_is_removed() {
    let m = Machine::new();
    let hub = m.hub("hub");
    let replies = Replies::default();
    let keychain = Keychain::Fake(m.dir.join("keychain"));
    let send = || {
        let setup = Setup {
            hub: &hub,
            home: &m.home,
            base_env: &[],
            keychain: &keychain,
            claude: &m.dir.join("missing-claude"),
            server: Path::new("/missing-server"),
        };
        replies.send(&setup, None, "Hello", &[], util::now_ms())
    };
    let hold = m.take(util::now_ms()).unwrap();

    let refused = send().unwrap_err();

    assert_eq!((refused.status, refused.code), (409, "update_running"));
    assert_eq!(assistant::chats(&hub).unwrap().as_array().unwrap().len(), 0);
    drop(hold);
    send().unwrap();
    let t = Instant::now();
    while replies.busy().is_some() {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
}

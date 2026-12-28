#![cfg(unix)]
//! The app runner against a fake `claude` (tests/fixtures/fake-claude.sh): scheduling, timeout
//! kill, one spawn per run, restart, and what a session gets (argv, cwd, env).
mod common;

use common::tmp;
use dtech_aidlc_core::runner::{self, Run};
use dtech_aidlc_core::runner_loop::{group_alive, Runner};
use dtech_aidlc_core::spawn::{Tools, ALLOW_ENV, BG_WAIT};
use dtech_aidlc_core::{config, home, hub, intent, session_live, task, util};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A temp hub with its own test home, a token, one repo and one task. Dropping it stops every
/// session the test left running.
struct Fx {
    dir: PathBuf,
    hub: PathBuf,
    home: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("stop"), "");
        for (_, r) in runner::all(&self.hub) {
            if let (true, Some(pid)) = (r.state == "running", r.pid) {
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{pid}")])
                    .status();
            }
        }
    }
}

fn hub_fixture(cfg: &[(&str, Value)]) -> Fx {
    let dir = tmp();
    let (hub, home) = (dir.join("hub"), dir.join("home"));
    hub::init(&home, &hub, Some("Hub")).unwrap();
    let hub = hub.canonicalize().unwrap();
    home::token_or_create(&home).unwrap();
    std::fs::write(
        dtech_aidlc_core::repos::path(&hub),
        r#"{"repos":[{"name":"a","github":"acme/a","description":"Repo A"}]}"#,
    )
    .unwrap();
    let mut c = config::load(&hub).unwrap();
    for (k, v) in cfg {
        c.insert((*k).into(), v.clone());
    }
    config::write(&hub, &c).unwrap();
    task::new(&hub, "T", "", task::TaskType::Feature, vec![]).unwrap();
    Fx { dir, hub, home }
}

/// A task intent (queued by `add_intent`) with the given `queued_at`.
fn add(fx: &Fx, title: &str, queued_at: i64) -> String {
    let id = task::add_intent(&fx.hub, "cli", "t-0001", title, None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    set(fx, &id, |r| r.queued_at = queued_at);
    id
}

fn set(fx: &Fx, id: &str, f: impl FnOnce(&mut Run)) {
    runner::update(&fx.hub, id, |cur| -> Result<Run, ()> {
        let mut r = cur.unwrap();
        f(&mut r);
        Ok(r)
    })
    .unwrap()
    .unwrap();
}

fn run(fx: &Fx, id: &str) -> Run {
    runner::load(&fx.hub, id).unwrap().unwrap()
}

/// The fake as `<dir>/fakebin/fake-claude` in `mode`. Note 2: every tool path is absolute and
/// inside the test temp dir; `gh` does not exist in step 11.
fn fake(fx: &Fx, mode: &str) -> Tools {
    let bin = fx.dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("fake-claude");
    let text =
        include_str!("fixtures/fake-claude.sh").replace("__DIR__", &fx.dir.display().to_string());
    std::fs::write(&claude, text).unwrap();
    Command::new("chmod")
        .arg("755")
        .arg(&claude)
        .status()
        .unwrap();
    std::fs::write(fx.dir.join("fake.mode"), mode).unwrap();
    let t = Tools {
        claude,
        gh: fx.dir.join("missing-gh"),
        github_url: format!("file://{}/remotes/", fx.dir.display()),
    };
    checked(fx, t)
}

fn checked(fx: &Fx, t: Tools) -> Tools {
    for p in [&t.claude, &t.gh] {
        assert!(
            p.is_absolute() && p.starts_with(&fx.dir),
            "{} is not a test tool",
            p.display()
        );
    }
    t
}

fn base_env(fx: &Fx) -> Vec<(String, String)> {
    let cli = PathBuf::from(env!("CARGO_BIN_EXE_dtech-aidlc"));
    let path = format!(
        "{}:{}:/usr/bin:/bin",
        fx.dir.join("fakebin").display(),
        cli.parent().unwrap().display()
    );
    vec![
        ("PATH".into(), path),
        ("HOME".into(), fx.dir.join("userhome").display().to_string()),
        ("DTECH_AIDLC_HOME".into(), fx.home.display().to_string()),
        (
            "DTECH_AIDLC_FAKE_KEYCHAIN".into(),
            fx.dir.join("keychain").display().to_string(),
        ),
    ]
}

fn runner_for(fx: &Fx, tools: Tools, env: Vec<(String, String)>) -> Runner {
    Runner::new(fx.hub.clone(), fx.home.clone(), tools, env)
}

fn calls(fx: &Fx) -> usize {
    std::fs::read_dir(fx.dir.join("calls"))
        .map(|d| d.count())
        .unwrap_or(0)
}

/// Ticks (with the real clock) until `id` is no longer `running`, for at most 10 s.
fn tick_until_exit(r: &mut Runner, fx: &Fx, id: &str) {
    let t = Instant::now();
    while run(fx, id).state == "running" {
        assert!(t.elapsed() < Duration::from_secs(10), "{id} still running");
        std::thread::sleep(Duration::from_millis(50));
        r.tick(util::now_ms());
    }
}

/// AC4: first come first served, at most `max_parallel` running.
#[test]
fn fcfs_and_max_parallel() {
    let fx = hub_fixture(&[]);
    let (a, b, c) = (add(&fx, "A", 1), add(&fx, "B", 2), add(&fx, "C", 3));
    let mut r = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r.tick(util::now_ms());
    let states = |fx: &Fx| [&a, &b, &c].map(|id| run(fx, id).state);
    assert_eq!(states(&fx), ["running", "queued", "queued"]);
    std::fs::write(fx.dir.join("stop"), "").unwrap();
    tick_until_exit(&mut r, &fx, &a);
    std::fs::remove_file(fx.dir.join("stop")).unwrap();
    assert_eq!(states(&fx), ["blocked", "running", "queued"]);

    let fx2 = hub_fixture(&[("max_parallel", json!(2))]);
    let ids = [add(&fx2, "A", 1), add(&fx2, "B", 2), add(&fx2, "C", 3)];
    let mut r2 = runner_for(&fx2, fake(&fx2, "sleep"), base_env(&fx2));
    r2.tick(util::now_ms());
    assert_eq!(
        ids.clone().map(|id| run(&fx2, &id).state),
        ["running", "running", "queued"]
    );
}

/// AC5: a session past `stage_timeout` loses its whole process group and is blocked.
#[test]
fn timeout_kills_group() {
    let fx = hub_fixture(&[("stage_timeout", json!("1m"))]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    let t0 = util::now_ms();
    r.tick(t0);
    let started = run(&fx, &id);
    assert_eq!(
        (started.state.as_str(), started.timeout_ms),
        ("running", Some(60_000))
    );
    let pid = started.pid.unwrap();
    let log = intent::intent_dir(&fx.hub, &id).join("runs/plan-1.log");
    let t = Instant::now();
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("fake: last line")
    {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    r.tick(t0 + 30_000);
    assert_eq!(run(&fx, &id).state, "running");
    r.tick(started.started_at.unwrap() + 61_000);
    let after = run(&fx, &id);
    assert_eq!(
        (after.state.as_str(), after.reason.as_deref()),
        ("blocked", Some("stage_timeout 1m exceeded"))
    );
    assert!(!group_alive(pid), "process group {pid} survived");
    let tail = runner::log_tail(&intent::intent_dir(&fx.hub, &id), &after).unwrap();
    assert!(tail.ends_with("fake: last line"), "{tail}");
}

/// Waits (at most 10 s) until the session's log `name` shows the fake's last line.
fn wait_for_log(fx: &Fx, id: &str, name: &str) {
    let log = intent::intent_dir(&fx.hub, id).join("runs").join(name);
    let t = Instant::now();
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("fake: last line")
    {
        assert!(t.elapsed() < Duration::from_secs(10), "{name} never filled");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The intent's `blocked` history entries.
fn blocked_entries(fx: &Fx, id: &str) -> Vec<Value> {
    intent::state(&fx.hub, id).unwrap()["history"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "blocked")
        .cloned()
        .collect()
}

/// AC-B5 (R4; signal 7): a session that times out, is retried and times out again leaves two
/// `blocked` runner entries in the history; the runner state and the kill are unchanged.
#[test]
fn timeout_twice_records_two_blocks() {
    let fx = hub_fixture(&[("stage_timeout", json!("1m"))]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    r.tick(util::now_ms());
    let first = run(&fx, &id);
    wait_for_log(&fx, &id, "plan-1.log");
    r.tick(first.started_at.unwrap() + 61_000);
    assert_eq!(run(&fx, &id).state, "blocked");
    assert!(!group_alive(first.pid.unwrap()));

    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    let second = run(&fx, &id);
    assert_eq!(second.state, "running");
    wait_for_log(&fx, &id, "plan-2.log");
    r.tick(second.started_at.unwrap() + 61_000);

    let after = run(&fx, &id);
    assert_eq!(
        (after.state.as_str(), after.reason.as_deref(), after.retries),
        ("blocked", Some("stage_timeout 1m exceeded"), 1)
    );
    assert!(!group_alive(second.pid.unwrap()), "second group survived");
    let blocks = blocked_entries(&fx, &id);
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    for e in &blocks {
        assert_eq!(
            (&e["via"], &e["stage"], &e["note"]),
            (
                &json!("runner"),
                &json!(after.stage),
                &json!("stage_timeout 1m exceeded")
            ),
            "{e}"
        );
        assert!(e["at"].is_string(), "{e}");
    }
}

/// AC-B6 (R4): a block applied to a paused entry (shutdown after a person paused the running
/// session) keeps it `paused` and writes no `blocked` entry.
#[test]
fn paused_entry_block_keeps_paused_and_writes_no_history() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    r.tick(util::now_ms());
    assert_eq!(run(&fx, &id).state, "running");
    wait_for_log(&fx, &id, "plan-1.log");
    runner::pause(&fx.hub, &id, util::now_ms()).unwrap();

    r.shutdown();

    assert_eq!(run(&fx, &id).state, "paused");
    assert!(blocked_entries(&fx, &id).is_empty());
}

/// Pause stops the running session's whole group on the next tick and spawns nothing until
/// Resume queues the stage again.
#[test]
fn pause_stops_session_until_resume() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    r.tick(util::now_ms());
    let started = run(&fx, &id);
    assert_eq!(started.state, "running");
    let pid = started.pid.unwrap();
    let log = intent::intent_dir(&fx.hub, &id).join("runs/plan-1.log");
    let t = Instant::now();
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("fake: last line")
    {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    runner::pause(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    assert!(!group_alive(pid), "process group {pid} survived the pause");
    let paused = run(&fx, &id);
    assert_eq!((paused.state.as_str(), paused.pid), ("paused", None));
    r.tick(util::now_ms());
    assert_eq!(calls(&fx), 1, "a paused intent spawned again");
    runner::resume(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    let again = run(&fx, &id);
    assert_eq!((again.state.as_str(), again.spawns), ("running", 2));
    r.shutdown();
}

/// P3b AC14 (core half): `shutdown` kills every session group it started and blocks its run.
#[test]
fn runner_shutdown_kills_and_blocks() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    r.tick(util::now_ms());
    let started = run(&fx, &id);
    assert_eq!(started.state, "running");
    let pid = started.pid.unwrap();
    let log = intent::intent_dir(&fx.hub, &id).join("runs/plan-1.log");
    let t = Instant::now();
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("fake: last line")
    {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(group_alive(pid));
    r.shutdown();
    assert!(!group_alive(pid), "process group {pid} survived");
    let after = run(&fx, &id);
    assert_eq!(
        (after.state.as_str(), after.reason.as_deref()),
        ("blocked", Some("stopped: dtech-aidlc-web exited"))
    );
}

/// AC6: one session per run; only Retry spawns again. Central DB AC14 (runner half): the run
/// log and `runner.lock` stay files, and no `runner.json` is written.
#[test]
fn one_spawn_per_run() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let _lock = dtech_aidlc_core::runner_loop::lock(&fx.hub).unwrap();
    let mut r = runner_for(&fx, fake(&fx, "exit1"), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let b = run(&fx, &id);
    assert_eq!(
        (calls(&fx), b.state.as_str(), b.reason.as_deref()),
        (1, "blocked", Some("session exited 1 without reporting or asking; read its last message below, then reply or retry"))
    );
    assert_eq!(b.exit, Some(1));
    let dir = intent::intent_dir(&fx.hub, &id);
    assert_eq!(b.log.as_deref(), Some("runs/plan-1.log"));
    assert!(dir.join("runs/plan-1.log").is_file());
    assert!(fx.hub.join(".dtech-aidlc/runner.lock").is_file());
    assert!(!dir.join("runner.json").exists());
    for _ in 0..3 {
        r.tick(util::now_ms());
    }
    assert_eq!(calls(&fx), 1);
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    let again = run(&fx, &id);
    assert_eq!(
        (again.state.as_str(), again.retries, again.spawns),
        ("running", 1, 2)
    );
    tick_until_exit(&mut r, &fx, &id);
    assert_eq!(calls(&fx), 2);
}

/// AC3: a restart keeps queued, awaiting and blocked entries; a running one is blocked.
#[test]
fn restart_keeps_states() {
    let fx = hub_fixture(&[]);
    let d = add(&fx, "D", 0);
    let mut r1 = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r1.tick(util::now_ms());
    assert_eq!(run(&fx, &d).state, "running");
    let d_pid = run(&fx, &d).pid.unwrap();
    let (a, b, c, e) = (
        add(&fx, "A", 1),
        add(&fx, "B", 2),
        add(&fx, "C", 3),
        add(&fx, "E", 4),
    );
    common::write_artifact(&fx.hub, &b, "plan");
    intent::report(&fx.hub, "cli", Some(&b), "plan").unwrap();
    set(&fx, &b, |r| r.state = "awaiting_approval".into());
    set(&fx, &c, |r| {
        r.state = "blocked".into();
        r.reason = Some("x".into());
    });
    r1.tick(util::now_ms());
    assert_eq!(run(&fx, &a).state, "queued", "the slot is taken");
    drop(r1);
    // E was running under the old serve, and its session is gone.
    let mut dead = Command::new("true").spawn().unwrap();
    let dead_pid = dead.id();
    dead.wait().unwrap();
    set(&fx, &e, |r| {
        r.state = "running".into();
        r.pid = Some(dead_pid);
        r.started_at = Some(util::now_ms());
    });

    let mut r2 = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r2.recover();
    let restart = "app serve restarted while plan was running; the session was stopped. Retry to run it again.";
    for id in [&d, &e] {
        let x = run(&fx, id);
        assert_eq!(
            (x.state.as_str(), x.reason.as_deref()),
            ("blocked", Some(restart)),
            "{id}"
        );
    }
    assert!(!group_alive(d_pid), "recover left the session running");
    let keep = |fx: &Fx| [run(fx, &b).state, run(fx, &c).state];
    assert_eq!(run(&fx, &a).state, "queued");
    assert_eq!(keep(&fx), ["awaiting_approval", "blocked"]);
    r2.tick(util::now_ms());
    // The slot D held is free now, so A may start; B and C keep their states.
    let ra = run(&fx, &a);
    assert!(
        ra.state == "queued" || (ra.state == "running" && ra.spawns == 1),
        "{ra:?}"
    );
    assert_eq!(keep(&fx), ["awaiting_approval", "blocked"]);
}

/// `ps -o <field>= -p <pid>`, trimmed.
fn ps(pid: u32, field: &str) -> String {
    let o = Command::new("ps")
        .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

/// R6: an ended session of an older version gives its process number back, so no later program with
/// that number can block a deletion. What may still run, and what has the new identity, stays.
#[test]
fn recover_forgets_ended_sessions_of_old_versions() {
    use std::os::unix::process::CommandExt;
    let fx = hub_fixture(&[]);
    let mut dead = Command::new("true").process_group(0).spawn().unwrap();
    dead.wait().unwrap();
    let mut alive = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let old = runner::Ident {
        born: None,
        shown: Some(runner::Shown {
            start: "Mon Jan  1 00:00:00 2001".into(),
            argv0: "sleep".into(),
        }),
    };
    let new = runner::Ident {
        born: Some("another start of the system/1".into()),
        ..old.clone()
    };
    let cases = [
        ("done", dead.id(), Some(&old), false),
        ("done", dead.id(), None, false),
        ("paused", dead.id(), Some(&old), false),
        ("running", dead.id(), Some(&old), false),
        ("done", alive.id(), Some(&old), true),
        ("paused", alive.id(), Some(&old), true),
        ("done", dead.id(), Some(&new), true),
    ];
    let ids: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(n, (state, pid, ident, _))| {
            let id = add(&fx, &format!("S{n}"), n as i64);
            set(&fx, &id, |r| {
                r.state = (*state).into();
                r.pid = Some(*pid);
                r.ident = ident.cloned();
            });
            id
        })
        .collect();

    runner_for(&fx, fake(&fx, "sleep"), base_env(&fx)).recover();

    let still_runs = alive.try_wait().unwrap().is_none();
    alive.kill().unwrap();
    alive.wait().unwrap();
    assert!(still_runs, "recover signalled a process it is not sure of");
    for (id, (state, pid, ident, stays)) in ids.iter().zip(cases) {
        let r = run(&fx, id);
        let expected = match stays {
            true => (Some(pid), ident.cloned()),
            false => (None, None),
        };
        assert_eq!((r.pid, r.ident), expected, "{state} {ident:?}");
        let state = if state == "running" { "blocked" } else { state };
        assert_eq!(r.state, state, "{ident:?}");
    }
}

/// P2c AC2: `recover` signals only a group whose recorded identity matches exactly.
#[test]
fn recover_needs_exact_ident() {
    use std::os::unix::process::CommandExt;
    let fx = hub_fixture(&[]);
    let tools = fake(&fx, "sleep");
    // 1. A real spawn through tick records the identity. First, because a tick ends a `running` entry
    // without a handle, and `recover` would not see it.
    let b = add(&fx, "B", 0);
    let mut r1 = runner_for(&fx, tools.clone(), base_env(&fx));
    r1.tick(util::now_ms());
    let rb = run(&fx, &b);
    assert_eq!(rb.state, "running", "{rb:?}");
    assert!(rb.ident.is_some(), "{rb:?}");
    let bpid = rb.pid.unwrap();
    drop(r1);
    // The clock was set since then: `ps` shows another start time for the same process.
    set(&fx, &b, |r| {
        let shown = r.ident.as_mut().unwrap().shown.as_mut().unwrap();
        shown.start = "Mon Jan  1 00:00:00 2001".into();
    });
    // 2. A foreign process whose command line holds the claude path, with a wrong start time.
    let a = add(&fx, "A", 1);
    let script = format!("sleep 30; : {}", tools.claude.display());
    let mut foreign = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .unwrap();
    let fpid = foreign.id();
    let t = Instant::now();
    while !ps(fpid, "command").contains(&tools.claude.display().to_string()) {
        assert!(t.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let argv0 = ps(fpid, "command")
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned();
    set(&fx, &a, |r| {
        r.state = "running".into();
        r.pid = Some(fpid);
        r.started_at = Some(util::now_ms());
        r.ident = Some(runner::Ident {
            born: None,
            shown: Some(runner::Shown {
                start: "Mon Jan  1 00:00:00 2001".into(),
                argv0,
            }),
        });
    });
    // 3. A P2b entry (no ident) on a live process group.
    let c = add(&fx, "C", 3);
    let mut p2b = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    set(&fx, &c, |r| {
        r.state = "running".into();
        r.pid = Some(p2b.id());
        r.started_at = Some(util::now_ms());
    });

    let mut r2 = runner_for(&fx, tools, base_env(&fx));
    r2.recover();
    for id in [&a, &b, &c] {
        assert_eq!(run(&fx, id).state, "blocked", "{id}");
    }
    let reason = |id: &str| run(&fx, id).reason.unwrap();
    for (id, pid) in [(&a, fpid), (&c, p2b.id())] {
        let expected = format!("app serve restarted while plan was running; process {pid} may still be its session. Look at it with ps -fp {pid} before you retry.");
        assert_eq!(reason(id), expected);
    }
    assert!(reason(&b).contains("the session was stopped"));
    assert!(group_alive(fpid), "recover signalled a foreign group");
    assert!(foreign.try_wait().unwrap().is_none());
    assert!(
        p2b.try_wait().unwrap().is_none(),
        "recover signalled a P2b entry"
    );
    let t = Instant::now();
    while group_alive(bpid) {
        assert!(
            t.elapsed() < Duration::from_secs(6),
            "recorded session survived recover"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Whole groups, so `sh`'s `sleep` child does not outlive the test.
    for ch in [&mut foreign, &mut p2b] {
        Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", ch.id())])
            .status()
            .unwrap();
        ch.wait().unwrap();
    }
}

// ---- No second session beside one that still runs ----

/// The sessions a test started. Dropping it kills their process groups, also when an assertion
/// failed: `Fx` only knows the recorded process of a `running` run.
struct Sessions<'a> {
    fx: &'a Fx,
    pids: Vec<u32>,
}

impl Drop for Sessions<'_> {
    fn drop(&mut self) {
        let recorded = runner::all(&self.fx.hub);
        self.pids.extend(recorded.iter().filter_map(|(_, r)| r.pid));
        for pid in self.pids.iter().filter(|pid| group_alive(**pid)) {
            util::signal_group(*pid, util::SIGKILL);
        }
    }
}

impl Sessions<'_> {
    fn of(fx: &Fx) -> Sessions<'_> {
        Sessions { fx, pids: vec![] }
    }

    /// Ticks until the first session of `id` runs and has written its log. Returns its process.
    fn first(&mut self, r: &mut Runner, id: &str) -> u32 {
        r.tick(util::now_ms());
        let started = run(self.fx, id);
        let pid = started.pid.unwrap();
        self.pids.push(pid);
        assert_eq!((&*started.state, started.spawns), ("running", 1));
        wait_for_log(self.fx, id, "plan-1.log");
        pid
    }
}

/// Makes the record of `id` one of an older version whose start time does not fit any more.
fn make_unsure(fx: &Fx, id: &str) {
    set(fx, id, |r| {
        let ident = r.ident.as_mut().unwrap();
        ident.born = None;
        ident.shown.as_mut().unwrap().start = "Mon Jan  1 00:00:00 2001".into();
    });
}

fn kill_and_wait(pid: u32) {
    util::signal_group(pid, util::SIGKILL);
    let t = Instant::now();
    while group_alive(pid) {
        assert!(t.elapsed() < Duration::from_secs(10), "{pid} still alive");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Ticks, and checks that `id` got no session beside the one in `before`, and why.
fn assert_not_started(r: &mut Runner, fx: &Fx, id: &str, before: &Run) {
    r.tick(util::now_ms());
    let after = run(fx, id);
    let pid = before.pid.unwrap();
    assert_eq!(after.state, "blocked", "{after:?}");
    assert_eq!(
        (after.pid, &after.ident, after.spawns),
        (before.pid, &before.ident, before.spawns)
    );
    assert_eq!(calls(fx), 1, "a second session was started");
    assert!(group_alive(pid), "the unsure process was signalled");
    let reason = after.reason.unwrap();
    for part in [
        "No new session was started".to_owned(),
        format!("Process {pid} has the number of that session"),
        format!("`ps -fp {pid}`"),
    ] {
        assert!(reason.contains(&part), "{part:?} not in {reason}");
    }
}

fn pause_and_resume(fx: &Fx, id: &str) {
    runner::pause(&fx.hub, id, util::now_ms()).unwrap();
    runner::resume(&fx.hub, id, util::now_ms()).unwrap();
}

/// R6, AC14: while nobody can tell whether the earlier session still runs, neither Resume nor Retry
/// starts another one, and its worktrees cannot be removed. This ends with the process.
#[test]
fn unsure_session_lets_no_other_start() {
    use dtech_aidlc_core::{audit::Via, removal};
    // Paused before the hub started again, then resumed.
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let tools = fake(&fx, "hang");
    let mut sessions = Sessions::of(&fx);
    let mut old = runner_for(&fx, tools.clone(), base_env(&fx));
    let pid = sessions.first(&mut old, &id);
    drop(old);
    make_unsure(&fx, &id);
    let before = run(&fx, &id);
    runner::pause(&fx.hub, &id, util::now_ms()).unwrap();
    let mut r = runner_for(&fx, tools, base_env(&fx));
    r.recover();
    runner::resume(&fx.hub, &id, util::now_ms()).unwrap();
    assert_not_started(&mut r, &fx, &id, &before);
    pause_and_resume(&fx, &id);
    assert_not_started(&mut r, &fx, &id, &before);

    intent::close(&fx.hub, &id, "not needed").unwrap();
    let refused = removal::remove(&fx.hub, &id, Via::Cli).unwrap_err();
    assert_eq!(refused.code, "session_running");
    kill_and_wait(pid);
    removal::remove(&fx.hub, &id, Via::Cli).unwrap();

    // Blocked by the start of the hub, then retried.
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let tools = fake(&fx, "hang");
    let mut sessions = Sessions::of(&fx);
    let mut old = runner_for(&fx, tools.clone(), base_env(&fx));
    let pid = sessions.first(&mut old, &id);
    drop(old);
    make_unsure(&fx, &id);
    let before = run(&fx, &id);
    let mut r = runner_for(&fx, tools, base_env(&fx));
    r.recover();
    assert_eq!(run(&fx, &id).state, "blocked");
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    assert_not_started(&mut r, &fx, &id, &before);

    kill_and_wait(pid);
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    let again = run(&fx, &id);
    assert_eq!((&*again.state, again.spawns), ("running", 2));
    r.shutdown();
}

/// R6, AC14, BR-RUN-18: Pause and Resume between two ticks also end the earlier session.
#[test]
fn resume_before_the_next_tick_leaves_one_session() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut sessions = Sessions::of(&fx);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    let first = sessions.first(&mut r, &id);
    pause_and_resume(&fx, &id);

    r.tick(util::now_ms());

    let again = run(&fx, &id);
    assert!(!group_alive(first), "two sessions: {first} and {again:?}");
    assert_eq!((&*again.state, again.spawns), ("running", 2));
    assert_ne!(again.pid, Some(first));
    r.shutdown();
}

/// R6, AC14, BR-RUN-09: the session of a hub that was killed ends before the next one starts,
/// whether its run was resumed before or after the hub started again.
#[test]
fn left_over_session_is_stopped_before_the_next_starts() {
    for resumed_before in [false, true] {
        let fx = hub_fixture(&[]);
        let id = add(&fx, "A", 1);
        let tools = fake(&fx, "hang");
        let mut sessions = Sessions::of(&fx);
        let mut old = runner_for(&fx, tools.clone(), base_env(&fx));
        let first = sessions.first(&mut old, &id);
        drop(old);
        runner::pause(&fx.hub, &id, util::now_ms()).unwrap();
        let mut r = runner_for(&fx, tools, base_env(&fx));
        if resumed_before {
            runner::resume(&fx.hub, &id, util::now_ms()).unwrap();
            r.recover();
        } else {
            r.recover();
            runner::resume(&fx.hub, &id, util::now_ms()).unwrap();
        }

        r.tick(util::now_ms());

        let again = run(&fx, &id);
        let case = format!("resumed before: {resumed_before}, {again:?}");
        assert!(!group_alive(first), "{first} still runs, {case}");
        assert_eq!((&*again.state, again.spawns), ("running", 2), "{case}");
        assert_ne!(again.pid, Some(first), "{case}");
        r.shutdown();
    }
}

/// BR-RUN-08, BR-RUN-18: a resumed run that waits for a slot does not keep its earlier session.
#[test]
fn resumed_session_does_not_run_on_in_the_queue() {
    let fx = hub_fixture(&[("max_parallel", json!(1))]);
    let x = add(&fx, "X", 1);
    let mut sessions = Sessions::of(&fx);
    let mut r = runner_for(&fx, fake(&fx, "hang"), base_env(&fx));
    let first = sessions.first(&mut r, &x);
    let y = add(&fx, "Y", 2);
    pause_and_resume(&fx, &x);

    r.tick(util::now_ms());

    let waiting = run(&fx, &x);
    assert!(!group_alive(first), "{first} still runs: {waiting:?}");
    assert_eq!((&*waiting.state, waiting.pid), ("queued", None));
    assert_eq!(run(&fx, &y).state, "running");
    r.shutdown();
}

/// The recorded call `n`: argv (NUL-separated), cwd, env lines.
fn call(fx: &Fx, n: usize) -> (Vec<String>, String, Vec<(String, String)>) {
    let d = fx.dir.join(format!("calls/{n}"));
    let argv = std::fs::read_to_string(d.join("argv")).unwrap();
    let argv = argv
        .trim_end_matches('\0')
        .split('\0')
        .map(str::to_owned)
        .collect();
    let cwd = std::fs::read_to_string(d.join("cwd"))
        .unwrap()
        .trim_end()
        .to_owned();
    let env = std::fs::read_to_string(d.join("env")).unwrap();
    let env = env
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    (argv, cwd, env)
}

/// Live log: stream-json events land in the run log as readable lines; the intent's model is
/// the session's `--model` only, never a stage agent's.
#[test]
fn spawn_streams_readable_log_with_intent_model() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    intent::set_model(&fx.hub, "cli", &id, "claude-fable-5-2").unwrap();
    let mut r = runner_for(&fx, fake(&fx, "stream"), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let (argv, _, _) = call(&fx, 1);
    let after = |flag: &str| argv.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());
    assert_eq!(after("--output-format").as_deref(), Some("stream-json"));
    assert!(argv.contains(&"--verbose".to_owned()));
    assert_eq!(after("--model").as_deref(), Some("claude-fable-5-2"));
    // The session is the loop manager itself, so stage agents are direct subagents (live log).
    assert_eq!(
        after("--agent").as_deref(),
        Some("dtech-aidlc-loop-manager")
    );
    let agents: Value = serde_json::from_str(&after("--agents").unwrap()).unwrap();
    // Stage agents keep their configured models; only the session's `--model` is the intent's.
    assert_eq!(
        agents["dtech-aidlc-planner"]["model"],
        dtech_aidlc_core::config::model_for(&fx.hub, "dtech-aidlc-planner")
            .unwrap()
            .0
    );
    assert_ne!(agents["dtech-aidlc-planner"]["model"], "claude-fable-5-2");
    // The board shows both: the session's model and the stage agent's.
    let ai = dtech_aidlc_core::runner::load(&fx.hub, &id)
        .unwrap()
        .unwrap()
        .ai["plan"]
        .clone();
    assert_eq!(ai["agent"], "dtech-aidlc-loop-manager");
    assert_eq!(ai["model"], "claude-fable-5-2");
    assert_eq!(ai["stage_agent"]["agent"], "dtech-aidlc-planner");
    assert_eq!(ai["stage_agent"]["model"], "opus");
    // The pump threads may still be writing the last lines when the exit is seen.
    let path = intent::intent_dir(&fx.hub, &id).join("runs/plan-1.log");
    let t = Instant::now();
    let mut log = String::new();
    while !log.contains("✓ result") && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
        log = std::fs::read_to_string(&path).unwrap_or_default();
    }
    for line in [
        "· session started · model claude-fable-5-2",
        "thinking: Plan first.",
        "→ Bash: dtech-aidlc next",
        "← stage plan",
        "fake: on stderr",
        "✓ result: success · 2 turns · 1s",
    ] {
        assert!(log.lines().any(|l| l == line), "{line:?} not in:\n{log}");
    }
    assert!(!log.contains("\"type\""), "raw JSON in the log:\n{log}");
}

/// AC9, AC10: the fake gets the session argv, the intent folder as cwd, and only allowlisted env.
/// AC6: a saved threshold reaches the sessions of a hub opened again; "auto" adds no argument.
#[test]
fn spawn_passes_the_auto_compact_threshold() {
    let threshold = |value: Value| {
        let fx = hub_fixture(&[]);
        let mut w = hub::workflow(&fx.hub).unwrap();
        w["auto_compact"] = value;
        hub::set_workflow(&fx.hub, &w, dtech_aidlc_core::audit::Via::Cli).unwrap();
        let id = add(&fx, "A", 1);
        // A new runner, as after a restart of the hub.
        let mut r = runner_for(&fx, fake(&fx, ""), base_env(&fx));
        r.tick(util::now_ms());
        tick_until_exit(&mut r, &fx, &id);
        let argv = call(&fx, 1).0;
        let at = argv.iter().position(|a| a == "--autocompact")?;
        Some(argv[at + 1].clone())
    };
    assert_eq!(threshold(json!(150_000)).as_deref(), Some("150000"));
    assert_eq!(threshold(json!("auto")), None);
}

#[test]
fn spawn_records_argv_cwd_env() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let tools = fake(&fx, "");
    let token = home::token(&fx.home).unwrap();
    let mut env = base_env(&fx);
    for (k, v) in [
        ("ANTHROPIC_API_KEY", "sk-x".to_owned()),
        ("CLAUDE_CODE_ENTRYPOINT", "cli".into()),
        ("GH_TOKEN", "ghp_x".into()),
        ("FOO", "bar".into()),
        ("LEAK", token.clone()),
    ] {
        env.push((k.into(), v));
    }
    std::fs::write(fx.dir.join("fake.mode"), "session").unwrap();
    let mut r = runner_for(&fx, tools.clone(), env);
    r.tick(util::now_ms());
    // The prompt is the first stdin message, not an argument.
    let prompt = &stdin_until(&fx, 1)[0];
    assert_eq!(
        prompt["message"],
        json!({"role": "user", "content": dtech_aidlc_core::spawn::prompt("plan", &id)})
    );
    emit(&fx, &[json!({"type": "result", "subtype": "success"})]);
    tick_until_exit(&mut r, &fx, &id);
    std::fs::write(fx.dir.join("fake.mode"), "").unwrap();
    let (argv, cwd, env) = call(&fx, 1);
    assert_eq!(argv[0], tools.claude.display().to_string());
    assert_eq!(argv[1..4], ["-p", "--input-format", "stream-json"]);
    assert!(argv.iter().all(|a| !a.contains("Require an argument")));
    assert!(argv.iter().any(|a| a == "--strict-mcp-config"));
    assert_eq!(cwd, intent::intent_dir(&fx.hub, &id).display().to_string());
    // `sh` itself adds PWD, SHLVL, OLDPWD and `_`.
    for (k, v) in &env {
        let ok = ALLOW_ENV.contains(&k.as_str())
            || matches!(
                k.as_str(),
                "DTECH_AIDLC_ROOT" | "DTECH_AIDLC_INTENT" | "PWD" | "SHLVL" | "OLDPWD" | "_"
            )
            || (k.as_str(), v.as_str()) == BG_WAIT;
        assert!(ok, "{k} leaked into the session env");
        assert!(!v.contains(&token), "{k} holds the token");
    }
    assert!(env.contains(&("DTECH_AIDLC_ROOT".into(), fx.hub.display().to_string())));
    // The telemetry hook gives the session's usage to this intent.
    assert!(env.contains(&("DTECH_AIDLC_INTENT".into(), id.clone())));
    // The runner's own session id, recorded so it can read the transcript's usage.
    let session = argv
        .windows(2)
        .find(|w| w[0] == "--session-id")
        .map(|w| w[1].clone())
        .expect("--session-id");
    assert_eq!(run(&fx, &id).session.as_deref(), Some(session.as_str()));
    let settings = intent::intent_dir(&fx.hub, &id).join("runs/settings.json");
    assert!(argv
        .windows(2)
        .any(|w| w[0] == "--settings" && Path::new(&w[1]) == settings));
    assert!(settings.is_file());

    // `claude_bin` from config.json when the env names no claude.
    let fx2 = hub_fixture(&[("claude_bin", json!(tools.claude.display().to_string()))]);
    let id2 = add(&fx2, "A", 1);
    let env2: Vec<(String, String)> = vec![
        (
            "DTECH_AIDLC_GH".into(),
            fx2.dir.join("missing-gh").display().to_string(),
        ),
        (
            "DTECH_AIDLC_GITHUB_URL".into(),
            format!("file://{}/remotes/", fx2.dir.display()),
        ),
    ];
    let t2 = Tools::from_env(&fx2.hub, &env2);
    assert_eq!(t2.claude, tools.claude);
    assert!(t2.gh.starts_with(&fx2.dir));
    let before = calls(&fx);
    let mut r2 = runner_for(&fx2, t2, base_env(&fx2));
    r2.tick(util::now_ms());
    tick_until_exit(&mut r2, &fx2, &id2);
    assert_eq!(
        calls(&fx),
        before + 1,
        "the configured claude_bin was not spawned"
    );
}

// ---- Step 12: the autonomous flow with gates and worktrees ----

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
            "-C",
        ])
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A hub with two `file://` remotes `acme/a` and `acme/b`; `a` has an existing path clone, `b`
/// is cloned into the hub at Build.
fn flow_fixture(cfg: &[(&str, Value)]) -> Fx {
    let fx = hub_fixture(cfg);
    for name in ["a", "b"] {
        let seed = fx.dir.join(format!("seed-{name}"));
        std::fs::create_dir_all(&seed).unwrap();
        git(&seed, &["init", "-q"]);
        std::fs::write(seed.join("README.md"), format!("{name}\n")).unwrap();
        git(&seed, &["add", "README.md"]);
        git(&seed, &["commit", "-q", "-m", "seed"]);
        let remotes = fx.dir.join("remotes/acme");
        std::fs::create_dir_all(&remotes).unwrap();
        git(
            &fx.dir,
            &[
                "clone",
                "-q",
                "--bare",
                &seed.display().to_string(),
                &remotes.join(format!("{name}.git")).display().to_string(),
            ],
        );
    }
    let clone_a = fx.dir.join("clones/a");
    std::fs::create_dir_all(clone_a.parent().unwrap()).unwrap();
    git(
        &fx.dir,
        &[
            "clone",
            "-q",
            &format!("file://{}/remotes/acme/a.git", fx.dir.display()),
            &clone_a.display().to_string(),
        ],
    );
    let repos = json!({"repos": [
        {"name": "a", "github": "acme/a", "description": "Repo A", "path": clone_a.display().to_string()},
        {"name": "b", "github": "acme/b", "description": "Repo B"},
    ]});
    std::fs::write(dtech_aidlc_core::repos::path(&fx.hub), repos.to_string()).unwrap();
    fx
}

/// The happy fake for `id`: one artifact per stage (Affected repos `a`, `b` at Design) and the
/// fake gh first on PATH.
fn flow_tools(fx: &Fx, id: &str) -> Tools {
    let mut t = fake(fx, "happy");
    std::fs::write(fx.dir.join("fake.id"), id).unwrap();
    let gh = fx.dir.join("fakebin/gh");
    std::fs::write(
        &gh,
        include_str!("fixtures/fake-gh.sh").replace("__DIR__", &fx.dir.display().to_string()),
    )
    .unwrap();
    Command::new("chmod").arg("755").arg(&gh).status().unwrap();
    t.gh = gh;
    let arts = fx.dir.join("artifacts");
    std::fs::create_dir_all(&arts).unwrap();
    for s in dtech_aidlc_core::stages::STAGES {
        let mut text = format!("# {}\n", s.id);
        for h in s.headings() {
            text += &format!("\n## {h}\nContent for {h}.\n");
        }
        if s.id == "design" {
            text += "\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n| a | api change | 1 |\n| b | client change | 2 |\n";
        }
        std::fs::write(arts.join(format!("{}.md", s.id)), text).unwrap();
        std::fs::write(arts.join(format!("{}.name", s.id)), s.artifact).unwrap();
    }
    checked(fx, t)
}

fn flow_env(fx: &Fx) -> Vec<(String, String)> {
    let mut env = base_env(fx);
    env.push((
        "GH_CONFIG_DIR".into(),
        fx.dir.join("ghconfig").display().to_string(),
    ));
    env.push((
        "DTECH_AIDLC_GITHUB_URL".into(),
        format!("file://{}/remotes/", fx.dir.display()),
    ));
    env
}

/// Ticks until `id` is neither running nor queued, for at most 120 s.
fn drive(r: &mut Runner, fx: &Fx, id: &str) -> Run {
    let t = Instant::now();
    loop {
        r.tick(util::now_ms());
        let x = run(fx, id);
        if !matches!(x.state.as_str(), "running" | "queued") {
            return x;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "{id} stuck: {x:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn call_stages(fx: &Fx) -> Vec<String> {
    (1..=calls(fx))
        .map(|n| {
            std::fs::read_to_string(fx.dir.join(format!("calls/{n}/stage")))
                .unwrap()
                .trim()
                .to_owned()
        })
        .collect()
}

fn revision(fx: &Fx, id: &str) -> String {
    intent::next(&fx.hub, "cli", Some(id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn holds(dir: &Path, needle: &[u8]) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = holds(&p, needle) {
                return Some(f);
            }
        } else if std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle)) {
            return Some(p);
        }
    }
    None
}

/// AC8, AC10, AC11, AC12, AC20: Plan..Test run unattended, Deploy and Maintain wait for a person.
#[test]
fn delegated_flow_to_done() {
    let fx = flow_fixture(&[]);
    let id = add(&fx, "Flow", 1);
    let tools = flow_tools(&fx, &id);
    let mut r = runner_for(&fx, tools.clone(), flow_env(&fx));
    let x = drive(&mut r, &fx, &id);
    let tail = runner::log_tail(&intent::intent_dir(&fx.hub, &id), &x).unwrap_or_default();
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "deploy"),
        "{x:?}\n{tail}"
    );
    let st = common::state(&fx.hub, &id);
    for s in ["plan", "design", "build", "test"] {
        let ok = st["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["action"] == "approve" && h["stage"] == s && h["via"] == "agent-review");
        assert!(ok, "{s} not approved by agent review");
    }
    // P2d D5: every frozen repo's base commit was recorded at Build start.
    let rows = st["repos"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        let b = row["base"].as_str().unwrap_or_default();
        assert!(
            b.len() == 40
                && b.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "{row}"
        );
    }
    let n = calls(&fx);
    for _ in 0..3 {
        r.tick(util::now_ms());
    }
    assert_eq!(
        (calls(&fx), run(&fx, &id).state.as_str()),
        (n, "awaiting_approval")
    );
    intent::gate(
        &fx.hub,
        "board",
        &id,
        "deploy",
        "approve",
        Some(&revision(&fx, &id)),
        None,
    )
    .unwrap();
    r.tick(util::now_ms());
    let m = run(&fx, &id);
    assert_eq!(
        (m.state.as_str(), m.stage.as_str(), m.spawns, m.retries),
        ("running", "maintain", 1, 0)
    );
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "maintain")
    );
    intent::gate(
        &fx.hub,
        "board",
        &id,
        "maintain",
        "approve",
        Some(&revision(&fx, &id)),
        None,
    )
    .unwrap();
    r.tick(util::now_ms());
    assert_eq!(run(&fx, &id).state, "done");

    assert_eq!(
        call_stages(&fx),
        ["plan", "design", "build", "test", "deploy", "maintain"]
    );
    let idir = intent::intent_dir(&fx.hub, &id);
    let wts = fx.hub.join(".dtech-aidlc/worktrees").join(&id);
    let clone_a = fx.dir.join("clones/a");
    let home = fx.home.display().to_string();
    for (i, stage) in call_stages(&fx).iter().enumerate() {
        let n = i + 1;
        let (argv, cwd, env) = call(&fx, n);
        let early = matches!(stage.as_str(), "plan" | "design");
        let had = fx.dir.join(format!("calls/{n}/had-worktrees")).exists();
        if early {
            assert_eq!(
                (cwd.as_str(), had),
                (idir.display().to_string().as_str(), false),
                "{stage}"
            );
        } else {
            assert_eq!(cwd, wts.display().to_string(), "{stage}");
        }
        let loop_text = dtech_aidlc_core::spawn::prompt("plan", &id);
        let sent = stdin_of(&fx, n)[0]["message"]["content"].clone();
        assert!(argv.iter().all(|a| *a != sent), "{stage}: prompt in argv");
        if matches!(stage.as_str(), "deploy" | "maintain") {
            assert_eq!(sent, dtech_aidlc_core::spawn::prompt(stage, &id));
            assert_ne!(sent, loop_text);
        } else {
            assert_eq!(sent, loop_text, "{stage}");
        }
        let settings: Value = serde_json::from_str(
            &std::fs::read_to_string(fx.dir.join(format!("calls/{n}/settings.json"))).unwrap(),
        )
        .unwrap();
        let deny: Vec<&str> = settings["permissions"]["deny"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for c in ["approve", "reject", "back", "skip", "close", "decide"] {
            assert!(
                deny.contains(&format!("Bash(dtech-aidlc {c}:*)").as_str()),
                "{stage}: {c}"
            );
        }
        for rule in [
            "Bash(dtech-aidlc token:*)",
            "Bash(gh pr merge:*)",
            "Read(~/.dtech-aidlc/token)",
            &format!("Read(/{home}/token)"),
        ] {
            assert!(deny.contains(&rule), "{stage}: {rule}");
        }
        let state_rule = format!(
            "Edit(/{}/.dtech-aidlc/intents/*/state.json)",
            fx.hub.display()
        );
        assert!(deny.contains(&state_rule.as_str()), "{stage}");
        let clone_rule = format!("Edit(/{}/**)", clone_a.display());
        assert_eq!(
            deny.contains(&clone_rule.as_str()),
            early,
            "{stage}: base clone rule"
        );
        if stage == "deploy" {
            let path = &env.iter().find(|(k, _)| k == "PATH").unwrap().1;
            assert!(
                path.starts_with(&fx.dir.join("fakebin").display().to_string()),
                "{path}"
            );
            for k in ["HOME", "GH_CONFIG_DIR"] {
                assert!(env.iter().any(|(e, _)| e == k), "{k} missing at deploy");
            }
        }
    }
    for name in ["a", "b"] {
        assert_eq!(
            git(&wts.join(name), &["rev-parse", "--abbrev-ref", "HEAD"]),
            format!("aidlc/{id}")
        );
    }
    let gh = std::fs::read_to_string(fx.dir.join("gh.log")).unwrap();
    assert!(gh.lines().any(|l| l.starts_with("pr create")), "{gh}");
    let token = home::token(&fx.home).unwrap();
    for d in [&idir, &wts] {
        assert_eq!(holds(d, token.as_bytes()), None, "token found");
    }
}

/// P3b AC2: the strict fake refuses `Write(path)` deny rules, as real Claude Code does.
#[test]
fn fake_claude_rejects_write_denies() {
    let fx = hub_fixture(&[]);
    let tools = fake(&fx, "");
    let settings = fx.dir.join("deny.json");
    std::fs::write(&settings, r#"{"permissions":{"deny":["Write(//x)"]}}"#).unwrap();
    let out = Command::new("sh")
        .arg(&tools.claude)
        .arg("--settings")
        .arg(&settings)
        .args(["-p", "x"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is not matched by file permission checks")
    );
}

/// P3b AC2: a runner session under the strict fake completes Plan with the generated denies.
#[test]
fn plan_completes_with_edit_only_denies() {
    let fx = flow_fixture(&[]);
    let id = add(&fx, "Plan only", 1);
    let tools = flow_tools(&fx, &id);
    std::fs::write(fx.dir.join("fake.mode.design"), "exit1").unwrap();
    let mut r = runner_for(&fx, tools, flow_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let idir = intent::intent_dir(&fx.hub, &id);
    assert!(idir.join("intent.md").exists());
    let plan = common::state(&fx.hub, &id)["stages"]["plan"]["status"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(matches!(plan.as_str(), "ready" | "approved"), "{plan}");
    let settings = std::fs::read_to_string(fx.dir.join("calls/1/settings.json")).unwrap();
    assert!(!settings.contains("Write("), "{settings}");
    assert_eq!(
        holds(
            &idir.join("runs"),
            b"is not matched by file permission checks"
        ),
        None
    );
}

/// AC8: a human Design gate stops the run; a board reject runs Design again.
#[test]
fn human_design_waits() {
    let gates = json!({"plan": "delegated", "design": "human", "build": "delegated", "test": "delegated", "deploy": "human", "maintain": "human"});
    let fx = flow_fixture(&[("gates", gates)]);
    let id = add(&fx, "Human", 1);
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "design"),
        "{x:?}"
    );
    assert_eq!(
        common::state(&fx.hub, &id)["stages"]["design"]["status"],
        "ready"
    );
    intent::gate(
        &fx.hub,
        "board",
        &id,
        "design",
        "reject",
        Some(&revision(&fx, &id)),
        Some("x"),
    )
    .unwrap();
    r.tick(util::now_ms());
    let again = run(&fx, &id);
    assert_eq!(
        (again.state.as_str(), again.stage.as_str(), again.spawns),
        ("running", "design", 2)
    );
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "design")
    );
    assert_eq!(call_stages(&fx), ["plan", "design", "design"]);
}

/// AC17 runner half: Build asking for another repo set is blocked with the `back` hint.
#[test]
fn repos_change_blocks() {
    let fx = flow_fixture(&[]);
    let id = add(&fx, "Change", 1);
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    std::fs::write(fx.dir.join("fake.mode.build"), "repos-change").unwrap();
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("blocked", "build"),
        "{x:?}"
    );
    assert!(
        x.reason
            .as_deref()
            .unwrap()
            .contains(&format!("dtech-aidlc back {id} design")),
        "{x:?}"
    );
    assert_eq!(call_stages(&fx), ["plan", "design", "build"]);
}

/// Note 3: Build with no frozen repos (Design skipped) is blocked without a session.
#[test]
fn design_skipped_blocks_build() {
    let fx = hub_fixture(&[]);
    let task_id = add(&fx, "Skipped", 1);
    let plain = intent::start(&fx.hub, "cli", "Plain", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for id in [&task_id, &plain] {
        common::pass_stage(&fx.hub, id, "plan");
        intent::skip(&fx.hub, id, "design", "x").unwrap();
    }
    runner::run(&fx.hub, &plain, 2).unwrap();
    let mut r = runner_for(&fx, fake(&fx, ""), base_env(&fx));
    r.tick(util::now_ms());
    for id in [&task_id, &plain] {
        let x = run(&fx, id);
        assert_eq!(x.state, "blocked", "{id}");
        assert!(
            x.reason
                .as_deref()
                .unwrap()
                .starts_with("no affected repos frozen"),
            "{x:?}"
        );
    }
    assert_eq!(calls(&fx), 0);
}

/// P2c AC1: an awaiting entry with a stale `run.stage` stays awaiting, and its runner state stays
/// the same across ticks.
#[test]
fn awaiting_is_stable() {
    let gates = json!({"plan": "delegated", "design": "human", "build": "delegated", "test": "delegated", "deploy": "human", "maintain": "human"});
    let fx = hub_fixture(&[("gates", gates)]);
    let id = add(&fx, "A", 1);
    common::pass_stage(&fx.hub, &id, "plan");
    common::write_artifact(&fx.hub, &id, "design");
    intent::report(&fx.hub, "cli", Some(&id), "design").unwrap();
    set(&fx, &id, |r| r.stage = "plan".into());
    let mut r = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    let mut first = None;
    for _ in 0..6 {
        r.tick(util::now_ms());
        let x = run(&fx, &id);
        assert_eq!(
            (x.state.as_str(), x.stage.as_str(), x.spawns, x.retries),
            ("awaiting_approval", "design", 0, 0)
        );
        match &first {
            None => first = Some(x),
            Some(f) => assert_eq!(f, &x, "runner state changed"),
        }
    }
    assert_eq!(calls(&fx), 0);
}

/// P2c AC4: a move to `awaiting_approval` needs no free slot.
#[test]
fn await_needs_no_slot() {
    let gates = json!({"plan": "human", "design": "human", "build": "delegated", "test": "delegated", "deploy": "human", "maintain": "human"});
    let fx = hub_fixture(&[("gates", gates)]);
    let a = add(&fx, "A", 1);
    let b = add(&fx, "B", 2);
    common::write_artifact(&fx.hub, &b, "plan");
    intent::report(&fx.hub, "cli", Some(&b), "plan").unwrap();
    let mut r = runner_for(&fx, fake(&fx, "sleep"), base_env(&fx));
    r.tick(util::now_ms());
    assert_eq!(run(&fx, &a).state, "running");
    assert_eq!(run(&fx, &b).state, "awaiting_approval");
    std::fs::write(fx.dir.join("stop"), "").unwrap();
    tick_until_exit(&mut r, &fx, &a);
}

/// P2c AC7: a plain hub intent (no task) gets Affected repos at Design and builds in worktrees.
#[test]
fn plain_hub_intent_reaches_build() {
    let fx = flow_fixture(&[]);
    let id = intent::start(&fx.hub, "cli", "Plain", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    runner::run(&fx.hub, &id, 1).unwrap();
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    let x = drive(&mut r, &fx, &id);
    assert!(
        !x.reason
            .as_deref()
            .unwrap_or("")
            .contains("no affected repos frozen"),
        "{x:?}"
    );
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "deploy"),
        "{x:?}"
    );
    let stages = call_stages(&fx);
    let n = stages.iter().position(|s| s == "build").unwrap() + 1;
    assert!(fx.dir.join(format!("calls/{n}/had-worktrees")).exists());
}

// ---- P2c: AI profiles in the session env ----

const AI_SECRET: &str = "sk-test-SECRET-1234";

fn kc(fx: &Fx) -> dtech_aidlc_core::keychain::Keychain {
    dtech_aidlc_core::keychain::Keychain::Fake(fx.dir.join("keychain"))
}

/// Profiles `direct` (apikey), `gwb` (endpoint + bearer), `gwk` (endpoint + apikey) and `corp`
/// (endpoint + bearer, `default_model: sonnet`), each mapping all four aliases; keys stored for
/// the first three.
fn ai_profiles(fx: &Fx) {
    use dtech_aidlc_core::ai;
    let models =
        json!({"opus": "gw-opus", "sonnet": "gw-sonnet", "haiku": "gw-haiku", "fable": "gw-fable"});
    let ep = |auth: &str| json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": auth, "models": models});
    ai::upsert_profile(
        &fx.hub,
        "machine",
        &json!({"kind": "machine", "models": models}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::upsert_profile(
        &fx.hub,
        "direct",
        &json!({"kind": "apikey", "models": models}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::upsert_profile(
        &fx.hub,
        "gwb",
        &ep("bearer"),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::upsert_profile(
        &fx.hub,
        "gwk",
        &ep("apikey"),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let mut corp = ep("bearer");
    corp["default_model"] = json!("sonnet");
    ai::upsert_profile(&fx.hub, "corp", &corp, dtech_aidlc_core::audit::Via::Cli).unwrap();
    for p in ["direct", "gwb", "gwk"] {
        ai::set_key(
            &fx.hub,
            &kc(fx),
            p,
            AI_SECRET,
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
    }
}

fn seeded_env(fx: &Fx) -> Vec<(String, String)> {
    let mut env = base_env(fx);
    for k in ["ANTHROPIC_API_KEY", "GH_TOKEN", "GITHUB_TOKEN"] {
        env.push((k.into(), "parent".into()));
    }
    env.push(("CLAUDE_CODE_X".into(), "1".into()));
    env
}

fn anthropic(env: &[(String, String)]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = env
        .iter()
        .filter(|(k, _)| k.starts_with("ANTHROPIC_"))
        .cloned()
        .collect();
    v.sort();
    v
}

/// P2c AC11: per profile kind the session gets exactly its `ANTHROPIC_*` set, nothing inherited.
#[test]
fn profile_env_per_kind() {
    let fx = hub_fixture(&[]);
    ai_profiles(&fx);
    let tools = fake(&fx, "");
    let models = [
        ("ANTHROPIC_DEFAULT_FABLE_MODEL", "gw-fable"),
        ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "gw-haiku"),
        ("ANTHROPIC_DEFAULT_OPUS_MODEL", "gw-opus"),
        ("ANTHROPIC_DEFAULT_SONNET_MODEL", "gw-sonnet"),
    ];
    let url = ("ANTHROPIC_BASE_URL", "https://gw.example");
    let cases = [
        ("machine", vec![]),
        ("direct", vec![("ANTHROPIC_API_KEY", AI_SECRET)]),
        ("gwb", vec![url, ("ANTHROPIC_AUTH_TOKEN", AI_SECRET)]),
        ("gwk", vec![url, ("ANTHROPIC_API_KEY", AI_SECRET)]),
    ];
    for (n, (p, want)) in cases.into_iter().enumerate() {
        dtech_aidlc_core::ai::set_active(&fx.hub, p, dtech_aidlc_core::audit::Via::Cli).unwrap();
        let id = add(&fx, p, n as i64);
        let mut r = runner_for(&fx, tools.clone(), seeded_env(&fx));
        r.tick(util::now_ms());
        tick_until_exit(&mut r, &fx, &id);
        let (_, _, env) = call(&fx, n + 1);
        let mut want: Vec<(String, String)> = want
            .into_iter()
            .chain(models)
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        want.sort();
        assert_eq!(anthropic(&env), want, "{p}");
        for (k, v) in &env {
            assert!(
                v != "parent"
                    && (!k.starts_with("CLAUDE_CODE_") || (k.as_str(), v.as_str()) == BG_WAIT)
                    && k != "GH_TOKEN"
                    && k != "GITHUB_TOKEN",
                "{p}: {k}={v}"
            );
        }
        assert_eq!(
            run(&fx, &id).ai[intent::current(&common::state(&fx.hub, &id))]["profile"],
            p
        );
    }
    assert_eq!(holds(&fx.hub, AI_SECRET.as_bytes()), None);
}

/// P2c AC12: an `inherit` agent gets the profile's `default_model`, recorded with its mapped id.
#[test]
fn inherit_uses_default_model() {
    let fx = hub_fixture(&[]);
    ai_profiles(&fx);
    dtech_aidlc_core::ai::set_key(
        &fx.hub,
        &kc(&fx),
        "corp",
        AI_SECRET,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    dtech_aidlc_core::ai::set_active(&fx.hub, "corp", dtech_aidlc_core::audit::Via::Cli).unwrap();
    let mut c = config::load(&fx.hub).unwrap();
    c.insert(
        "agents".into(),
        json!({"dtech-aidlc-loop-manager": "inherit"}),
    );
    config::write(&fx.hub, &c).unwrap();
    let id = add(&fx, "A", 1);
    common::pass_stage(&fx.hub, &id, "plan");
    let mut r = runner_for(&fx, fake(&fx, ""), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let (argv, _, _) = call(&fx, 1);
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--model" && w[1] == "sonnet"),
        "{argv:?}"
    );
    let d = &run(&fx, &id).ai["design"];
    assert_eq!(
        (&d["profile"], &d["model"], &d["model_source"]),
        (&json!("corp"), &json!("gw-sonnet"), &json!("default_model"))
    );
    assert!(d["at"].is_string());
    assert_eq!(holds(&fx.hub, AI_SECRET.as_bytes()), None);
}

/// P2c AC13: a running stage keeps its profile; only the next spawn sees the change.
#[test]
fn profile_change_mid_stage() {
    let fx = flow_fixture(&[]);
    ai_profiles(&fx);
    dtech_aidlc_core::ai::set_key(
        &fx.hub,
        &kc(&fx),
        "corp",
        AI_SECRET,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    dtech_aidlc_core::ai::upsert_profile(
        &fx.hub,
        "machine",
        &json!({"kind": "machine"}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    dtech_aidlc_core::ai::set_active(&fx.hub, "corp", dtech_aidlc_core::audit::Via::Cli).unwrap();
    let id = add(&fx, "A", 1);
    common::pass_stage(&fx.hub, &id, "plan");
    let mut r = runner_for(&fx, fake(&fx, "sleep"), flow_env(&fx));
    r.tick(util::now_ms());
    assert_eq!(run(&fx, &id).state, "running");
    dtech_aidlc_core::ai::set_active(&fx.hub, "machine", dtech_aidlc_core::audit::Via::Cli)
        .unwrap();
    std::fs::write(fx.dir.join("stop"), "").unwrap();
    tick_until_exit(&mut r, &fx, &id);
    std::fs::remove_file(fx.dir.join("stop")).unwrap();
    assert_eq!(run(&fx, &id).ai["design"]["profile"], "corp");
    common::pass_stage(&fx.hub, &id, "design");
    std::fs::write(fx.dir.join("fake.mode"), "").unwrap();
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let x = run(&fx, &id);
    assert_eq!(x.stage, "build", "{x:?}");
    assert_eq!(
        (&x.ai["design"]["profile"], &x.ai["build"]["profile"]),
        (&json!("corp"), &json!("machine"))
    );
    let (_, _, env) = call(&fx, 2);
    assert_eq!(anthropic(&env), vec![]);
}

/// The settings file of the first session, its log and its AI record, for an intent whose own
/// model is `model` on a DeepSeek profile with `options`.
fn session_on_deepseek(options: Value, model: &str) -> (Value, String, Value) {
    use dtech_aidlc_core::{ai, audit::Via};
    let fx = hub_fixture(&[]);
    let mut p = json!({"kind": "endpoint", "base_url": "https://api.deepseek.com/anthropic", "auth": "bearer",
        "default_model": "deepseek-flash", "models": {"opus": "deepseek-flash"}});
    for (k, v) in options.as_object().unwrap() {
        p[k] = v.clone();
    }
    ai::upsert_profile(&fx.hub, "ds", &p, Via::Cli).unwrap();
    ai::set_key(&fx.hub, &kc(&fx), "ds", AI_SECRET, Via::Cli).unwrap();
    ai::set_active(&fx.hub, "ds", Via::Cli).unwrap();
    let id = add(&fx, "A", 1);
    intent::set_model(&fx.hub, "cli", &id, model).unwrap();
    let mut r = runner_for(&fx, fake(&fx, ""), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let settings = std::fs::read_to_string(fx.dir.join("calls/1/settings.json")).unwrap();
    let x = run(&fx, &id);
    let log = intent::intent_dir(&fx.hub, &id).join(x.log.unwrap());
    (
        serde_json::from_str(&settings).unwrap(),
        std::fs::read_to_string(log).unwrap(),
        x.ai["plan"].clone(),
    )
}

/// AC20: the session starts, without the values and with a sentence that names the model.
#[test]
fn intent_model_unknown_to_the_table_starts_without_extra_body_and_level() {
    let off = json!({"thinking": "off", "temperature": 0.3});
    let (settings, log, record) = session_on_deepseek(off, "my-model");
    assert_eq!(settings["env"], Value::Null);
    let text = "Thinking off and temperature were not sent, because thinking off is not known to work with my-model.";
    assert_eq!(log.lines().next(), Some(text));
    assert_eq!(record["not_sent"], json!([text]));
    let (settings, log, _) = session_on_deepseek(json!({"reasoning": "max"}), "my-model");
    assert_eq!(settings["env"], Value::Null);
    assert!(log.starts_with("Reasoning level max was not sent"), "{log}");
}

#[test]
fn intent_model_v4_pro_gets_both() {
    let off = json!({"thinking": "off", "temperature": 0.3});
    let (settings, _, record) = session_on_deepseek(off, "deepseek-v4-pro");
    let body: Value =
        serde_json::from_str(settings["env"]["CLAUDE_CODE_EXTRA_BODY"].as_str().unwrap()).unwrap();
    assert_eq!(
        body,
        json!({"thinking": {"type": "disabled"}, "temperature": 0.3})
    );
    assert_eq!(settings["env"]["CLAUDE_CODE_EFFORT_LEVEL"], "auto");
    assert_eq!(record.get("not_sent"), None);
}

/// P2c AC14: profile problems block before any spawn; an auth failure is not respawned.
#[test]
fn profile_problems_block_before_spawn() {
    use std::os::unix::fs::PermissionsExt;
    let fx = hub_fixture(&[]);
    ai_profiles(&fx);
    dtech_aidlc_core::ai::set_active(&fx.hub, "corp", dtech_aidlc_core::audit::Via::Cli).unwrap();
    let tools = fake(&fx, "auth401");
    let blocked = |fx: &Fx, id: &str, r: &mut Runner| {
        r.tick(util::now_ms());
        let x = run(fx, id);
        assert_eq!(
            (x.state.as_str(), x.spawns, calls(fx)),
            ("blocked", 0, 0),
            "{x:?}"
        );
        assert!(x.reason.as_deref().unwrap().contains("corp"), "{x:?}");
        x.reason.unwrap()
    };
    let mut r = runner_for(&fx, tools.clone(), base_env(&fx));
    // 1. No key.
    let a = add(&fx, "A", 1);
    assert!(blocked(&fx, &a, &mut r).contains("no key set"));
    // 2. A keychain error.
    let uid = Command::new("id").arg("-u").output().unwrap();
    if String::from_utf8_lossy(&uid.stdout).trim() != "0" {
        let b = add(&fx, "B", 2);
        std::fs::set_permissions(
            fx.dir.join("keychain"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        let reason = blocked(&fx, &b, &mut r);
        std::fs::set_permissions(
            fx.dir.join("keychain"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        assert!(reason.contains("keychain error"), "{reason}");
    }
    // 3. The active profile removed from `profiles` by hand.
    let c = add(&fx, "C", 3);
    let mut cfg: Value =
        serde_json::from_str(&std::fs::read_to_string(config::path(&fx.hub)).unwrap()).unwrap();
    cfg["ai"]["profiles"]
        .as_object_mut()
        .unwrap()
        .remove("corp");
    std::fs::write(config::path(&fx.hub), cfg.to_string()).unwrap();
    blocked(&fx, &c, &mut r);
    // An auth failure: blocked once, never respawned.
    cfg["ai"]["active"] = json!("direct");
    std::fs::write(config::path(&fx.hub), cfg.to_string()).unwrap();
    let d = add(&fx, "D", 4);
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &d);
    let x = run(&fx, &d);
    assert_eq!(
        (x.state.as_str(), x.reason.as_deref(), x.spawns),
        ("blocked", Some("session exited 1 without reporting or asking; read its last message below, then reply or retry"), 1)
    );
    for _ in 0..5 {
        r.tick(util::now_ms());
    }
    assert_eq!((run(&fx, &d).spawns, calls(&fx)), (1, 1));
}

/// A profile `probe` (endpoint + bearer, key stored) mapping opus, sonnet and haiku.
fn probe_profile(fx: &Fx) {
    use dtech_aidlc_core::ai;
    let p = json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer",
                   "models": {"opus": "gw-opus", "sonnet": "gw-sonnet", "haiku": "gw-haiku"}});
    ai::upsert_profile(&fx.hub, "corp", &p, dtech_aidlc_core::audit::Via::Cli).unwrap();
    ai::set_key(
        &fx.hub,
        &kc(fx),
        "corp",
        AI_SECRET,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
}

/// P2c AC15: one probe per model through the runner's env, classified.
#[test]
fn ai_test_probes() {
    let fx = hub_fixture(&[]);
    probe_profile(&fx);
    let tools = fake(&fx, "probe");
    for (m, a) in [("gw-opus", "ok"), ("gw-sonnet", "401"), ("gw-haiku", "404")] {
        std::fs::write(fx.dir.join(format!("probe.{m}")), a).unwrap();
    }
    let env = seeded_env(&fx);
    let res = dtech_aidlc_core::runner_loop::ai_test(
        &fx.hub,
        &fx.home,
        &env,
        &kc(&fx),
        &tools,
        "corp",
        None,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let got: Vec<(&str, &str)> = res.iter().map(|p| (p.model.as_str(), p.status)).collect();
    assert_eq!(
        got,
        [
            ("gw-opus", "ok"),
            ("gw-sonnet", "no_permission"),
            ("gw-haiku", "model_not_found")
        ]
    );
    let se = dtech_aidlc_core::spawn::session_env(&fx.hub, &fx.home, &env, &kc(&fx), Some("corp"))
        .unwrap();
    let mut want: Vec<(String, String)> = se
        .vars
        .into_iter()
        .filter(|(k, _)| k != "DTECH_AIDLC_ROOT")
        .collect();
    want.sort();
    for n in 1..=3 {
        let (argv, _, env) = call(&fx, n);
        assert!(
            argv.contains(&"--output-format".to_owned())
                && argv.contains(&"--max-turns".to_owned()),
            "{argv:?}"
        );
        let mut env: Vec<(String, String)> = env
            .into_iter()
            .filter(|(k, _)| !matches!(k.as_str(), "PWD" | "SHLVL" | "OLDPWD" | "_"))
            .collect();
        env.sort();
        assert_eq!(env, want, "call {n}");
    }
    let v = last_test(&fx, "corp");
    assert_eq!(v["results"].as_array().unwrap().len(), 3);
    assert!(v["results"][0]["ms"].is_u64());
    assert_eq!(holds(&fx.hub, AI_SECRET.as_bytes()), None);
}

/// The profile's `last_test` as `ai::status` shows it.
fn last_test(fx: &Fx, profile: &str) -> Value {
    let v = dtech_aidlc_core::ai::status(&fx.hub, &kc(fx)).unwrap();
    v["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == profile)
        .unwrap()["last_test"]
        .clone()
}

/// P2c AC15: AI Test fails with the same text the runner blocks with.
#[test]
fn ai_test_error_equals_block() {
    use std::os::unix::fs::PermissionsExt;
    let uid = Command::new("id").arg("-u").output().unwrap();
    if String::from_utf8_lossy(&uid.stdout).trim() == "0" {
        return;
    }
    let fx = hub_fixture(&[]);
    probe_profile(&fx);
    dtech_aidlc_core::ai::set_active(&fx.hub, "corp", dtech_aidlc_core::audit::Via::Cli).unwrap();
    let tools = fake(&fx, "probe");
    let id = add(&fx, "A", 1);
    std::fs::set_permissions(
        fx.dir.join("keychain"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let e = dtech_aidlc_core::runner_loop::ai_test(
        &fx.hub,
        &fx.home,
        &base_env(&fx),
        &kc(&fx),
        &tools,
        "corp",
        None,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap_err();
    let mut r = runner_for(&fx, tools, base_env(&fx));
    r.tick(util::now_ms());
    std::fs::set_permissions(
        fx.dir.join("keychain"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(run(&fx, &id).reason.as_deref(), Some(e.as_str()));
    assert_eq!(calls(&fx), 0);
}

// ---- P2c: GitHub method B ----

const PAT: &str = "github_pat_TEST_SECRET_9876";

fn method_b(fx: &Fx, with_token: bool) {
    dtech_aidlc_core::github::set_method(&fx.hub, "B", dtech_aidlc_core::audit::Via::Cli).unwrap();
    if with_token {
        dtech_aidlc_core::github::set_token(
            &fx.hub,
            &kc(fx),
            PAT,
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
    }
}

/// P2c AC21: under B the session gets `GH_TOKEN`, an empty `GH_CONFIG_DIR` and the env-only git
/// credential helper, which answers with the token.
#[test]
fn method_b_env_and_helper() {
    let fx = flow_fixture(&[]);
    method_b(&fx, true);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, ""), flow_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let (_, _, env) = call(&fx, 1);
    let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(get("GH_TOKEN").as_deref(), Some(PAT));
    assert_eq!(
        get("GH_CONFIG_DIR"),
        Some(fx.hub.join(".dtech-aidlc/gh-b").display().to_string())
    );
    assert_eq!(get("GIT_CONFIG_COUNT").as_deref(), Some("2"));
    let mut c = Command::new("git");
    c.args(["-C"])
        .arg(fx.dir.join("clones/a"))
        .args(["credential", "fill"])
        .env("GIT_TERMINAL_PROMPT", "0");
    for k in [
        "GH_TOKEN",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_KEY_1",
        "GIT_CONFIG_VALUE_1",
    ] {
        c.env(k, get(k).unwrap());
    }
    let mut child = c
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\n\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines().any(|l| l == format!("password={PAT}")),
        "{text}"
    );
    assert_eq!(holds(&fx.hub, b"TEST_SECRET"), None);
}

/// P2c AC21, AC0: the delegated flow under B leaves the token in no hub file and no git config.
#[test]
fn delegated_flow_under_b_leaks_nothing() {
    let fx = flow_fixture(&[]);
    method_b(&fx, true);
    let id = add(&fx, "Flow", 1);
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "deploy"),
        "{x:?}"
    );
    intent::gate(
        &fx.hub,
        "board",
        &id,
        "deploy",
        "approve",
        Some(&revision(&fx, &id)),
        None,
    )
    .unwrap();
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "maintain"),
        "{x:?}"
    );
    let gh = std::fs::read_to_string(fx.dir.join("gh.env.log")).unwrap();
    assert!(
        gh.lines().any(|l| l
            == format!(
                "GH_TOKEN-set:yes GH_CONFIG_DIR:{}",
                fx.hub.join(".dtech-aidlc/gh-b").display()
            )),
        "{gh}"
    );
    assert_eq!(holds(&fx.hub, b"TEST_SECRET"), None);
    let wts = fx.hub.join(".dtech-aidlc/worktrees").join(&id);
    for d in [
        wts.join("a"),
        wts.join("b"),
        fx.dir.join("clones/a"),
        fx.hub.join(".dtech-aidlc/repos/b"),
    ] {
        let cfg = git(&d, &["config", "--list", "--show-origin"]);
        assert!(!cfg.contains("TEST_SECRET"), "{}: {cfg}", d.display());
    }
}

/// Deploy, reached through the delegated Test approval, with every push to `a` refused by the
/// remote as GitHub does for a missing workflow permission.
fn refused_at_deploy(fx: &Fx, who: &str) -> (String, Runner, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let hooks = fx.dir.join("remotes/acme/a.git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-receive");
    std::fs::write(&hook, format!("#!/bin/sh\necho \"refusing to allow {who} to create or update workflow \\`.github/workflows/ci.yml\\` without \\`workflow\\` scope {PAT}\"\nexit 1\n")).unwrap();
    std::fs::set_permissions(&hook, PermissionsExt::from_mode(0o755)).unwrap();
    let id = add(fx, "Flow", 1);
    let mut r = runner_for(fx, flow_tools(fx, &id), flow_env(fx));
    let x = drive(&mut r, fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("blocked", "deploy"),
        "{x:?}"
    );
    assert_eq!(call_stages(fx), ["plan", "design", "build", "test"]);
    assert_eq!(common::state(&fx.hub, &id)["stage"], "deploy");
    (id, r, hook)
}

#[test]
fn deploy_push_refused_for_workflow_blocks_then_retry_continues() {
    let fx = flow_fixture(&[]);
    let (id, mut r, hook) = refused_at_deploy(&fx, "an OAuth App");
    let view = runner::view(&fx.hub, &id);
    assert_eq!(
        (
            &view["block"]["kind"],
            &view["block"]["stage"],
            &view["block"]["repo"]
        ),
        (&json!("push_workflow_login"), &json!("deploy"), &json!("a"))
    );
    assert!(common::state(&fx.hub, &id)["repos"][0]["pushed"].is_null());
    std::fs::remove_file(hook).unwrap();
    runner::retry(&fx.hub, &id, util::now_ms()).unwrap();
    let x = drive(&mut r, &fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("awaiting_approval", "deploy"),
        "{x:?}"
    );
    assert_eq!(call_stages(&fx).last().unwrap(), "deploy");
    let branch = format!("refs/heads/aidlc/{id}");
    for (i, name) in ["a", "b"].into_iter().enumerate() {
        let remote = fx.dir.join(format!("remotes/acme/{name}.git"));
        let head = git(&remote, &["rev-parse", &branch]);
        assert_eq!(
            common::state(&fx.hub, &id)["repos"][i]["pushed"],
            json!(head)
        );
    }
}

#[test]
fn deploy_push_refused_under_token_leaks_nothing() {
    let fx = flow_fixture(&[]);
    method_b(&fx, true);
    let (id, _r, _) = refused_at_deploy(&fx, "a Personal Access Token");
    let view = runner::view(&fx.hub, &id);
    assert_eq!(view["block"]["kind"], "push_workflow_token");
    assert!(!view.to_string().contains("TEST_SECRET"), "{view}");
    assert!(!intent::detail(&fx.hub, &id)
        .unwrap()
        .to_string()
        .contains("TEST_SECRET"));
    assert_eq!(holds(&fx.hub, b"TEST_SECRET"), None);
}

/// P2c: B without a token blocks before any git call or spawn, with the D6 text.
#[test]
fn method_b_without_token_blocks() {
    let fx = flow_fixture(&[]);
    method_b(&fx, false);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, ""), flow_env(&fx));
    r.tick(util::now_ms());
    let x = run(&fx, &id);
    assert_eq!((x.state.as_str(), x.spawns, calls(&fx)), ("blocked", 0, 0));
    assert_eq!(x.reason.as_deref(), Some("GitHub method B: no token set; set it in Settings -> GitHub or dtech-aidlc github set-token"));
    assert!(
        !fx.hub.join(".dtech-aidlc/repos").exists(),
        "a git clone ran"
    );
}

// ---- P2d: AI Test masking ----

const MASK_PAT: &str = "ghp_TESTSECRET0000000000001";
const MASK_KEY: &str = "sk-TESTSECRET000000000002";
const MASK_BEARER: &str = "bt-TESTSECRET0000000003";

/// Method B with `MASK_PAT`, profile `apikey` (key `MASK_KEY`) and `corpb` (endpoint + bearer,
/// key `MASK_BEARER`).
fn mask_fixture(fx: &Fx) {
    use dtech_aidlc_core::ai;
    method_b(fx, false);
    dtech_aidlc_core::github::set_token(
        &fx.hub,
        &kc(fx),
        MASK_PAT,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::upsert_profile(
        &fx.hub,
        "apikey",
        &json!({"kind": "apikey"}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let ep = json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
    ai::upsert_profile(&fx.hub, "corpb", &ep, dtech_aidlc_core::audit::Via::Cli).unwrap();
    ai::set_key(
        &fx.hub,
        &kc(fx),
        "apikey",
        MASK_KEY,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    ai::set_key(
        &fx.hub,
        &kc(fx),
        "corpb",
        MASK_BEARER,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
}

/// P2d AC1: no secret of either profile run (PAT, apikey key, bearer key) reaches `detail` or a
/// hub file; each shows at most as `…` + its last 4.
#[test]
fn ai_test_masks_every_secret() {
    let fx = hub_fixture(&[]);
    mask_fixture(&fx);
    let tools = fake(&fx, "probe-env");
    let check = |details: &[String]| {
        for s in [MASK_PAT, MASK_KEY, MASK_BEARER] {
            for d in details {
                assert!(!d.contains(s), "{s} in detail: {d}");
            }
            assert_eq!(holds(&fx.hub, s.as_bytes()), None, "{s} in a hub file");
        }
        assert!(
            details.iter().all(|d| !d.contains("TESTSECRET")),
            "{details:?}"
        );
        assert_eq!(holds(&fx.hub, b"TESTSECRET"), None);
    };
    let mut all = Vec::new();
    for (p, tail) in [("apikey", "…0002"), ("corpb", "…0003")] {
        let res = dtech_aidlc_core::runner_loop::ai_test(
            &fx.hub,
            &fx.home,
            &base_env(&fx),
            &kc(&fx),
            &tools,
            p,
            None,
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
        let details: Vec<String> = res.iter().map(|r| r.detail.clone()).collect();
        check(&details);
        // The probe really printed the secrets (masked), so a silent fake cannot pass.
        for d in &details {
            assert!(d.contains("GH_TOKEN=…0001") && d.contains(tail), "{p}: {d}");
        }
        all.extend(details);
    }
    check(&all);
    // An `Err` after the env is built carries no secret either.
    std::fs::remove_file(&tools.claude).unwrap();
    let e = dtech_aidlc_core::runner_loop::ai_test(
        &fx.hub,
        &fx.home,
        &base_env(&fx),
        &kc(&fx),
        &tools,
        "corpb",
        None,
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap_err();
    assert!(!e.contains("TESTSECRET"), "{e}");
}

/// P2d AC3: two concurrent AI Tests keep both profiles' results (20 rounds).
#[test]
fn ai_tests_json_keeps_concurrent_entries() {
    let fx = hub_fixture(&[]);
    for p in ["p1", "p2"] {
        dtech_aidlc_core::ai::upsert_profile(
            &fx.hub,
            p,
            &json!({"kind": "machine"}),
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
    }
    let tools = fake(&fx, "probe");
    std::fs::write(fx.dir.join("probe.default"), "ok").unwrap();
    let key = dtech_aidlc_core::db::key(&fx.hub);
    for round in 0..20 {
        dtech_aidlc_core::db::open_default()
            .unwrap()
            .execute("DELETE FROM ai_tests WHERE hub = ?1", [&key])
            .unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for p in ["p1", "p2"] {
                let (fx, tools, barrier) = (&fx, &tools, &barrier);
                s.spawn(move || {
                    barrier.wait();
                    dtech_aidlc_core::runner_loop::ai_test(
                        &fx.hub,
                        &fx.home,
                        &base_env(fx),
                        &kc(fx),
                        tools,
                        p,
                        None,
                        dtech_aidlc_core::audit::Via::Cli,
                    )
                    .unwrap();
                });
            }
        });
        let (p1, p2) = (last_test(&fx, "p1"), last_test(&fx, "p2"));
        assert!(p1.is_object() && p2.is_object(), "round {round}: {p1} {p2}");
    }
}

/// P2d AC13f (runner half): a hub/repo heading conflict blocks Build before any session.
#[test]
fn ext_conflict_blocks_build_spawn() {
    let fx = flow_fixture(&[]);
    let clone_a = fx.dir.join("clones/a");
    std::fs::create_dir_all(clone_a.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(
        clone_a.join(".dtech-aidlc/templates/build.md"),
        "## extra\nfrom a\n",
    )
    .unwrap();
    git(&clone_a, &["add", "-A"]);
    git(&clone_a, &["commit", "-q", "-m", "ext"]);
    git(&clone_a, &["push", "-q", "origin", "HEAD:main"]);
    std::fs::create_dir_all(fx.hub.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(
        fx.hub.join(".dtech-aidlc/templates/build.md"),
        "## Extra\nfrom hub\n",
    )
    .unwrap();
    let id = add(&fx, "Conflict", 1);
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    let x = drive(&mut r, &fx, &id);
    // A start refused in `try_start` keeps the last run's `stage`; the intent itself is at Build.
    assert_eq!(x.state, "blocked", "{x:?}");
    assert_eq!(intent::current_of(&fx.hub, &id).unwrap(), "build");
    let reason = x.reason.unwrap_or_default();
    assert!(
        reason.starts_with("extensions invalid:") && reason.contains("## Extra"),
        "{reason}"
    );
    assert_eq!(call_stages(&fx), ["plan", "design"]);
    assert!(!fx.dir.join("calls/3").exists());
}

/// P2d AC13g: a hub-layer conflict blocks Plan too, before any session or worktree.
#[test]
fn ext_conflict_blocks_plan_spawn() {
    let fx = flow_fixture(&[]);
    let heading = dtech_aidlc_core::stages::get("plan").unwrap().headings()[0].to_uppercase();
    std::fs::create_dir_all(fx.hub.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(
        fx.hub.join(".dtech-aidlc/templates/plan.md"),
        format!("## {heading}\nx\n"),
    )
    .unwrap();
    let id = add(&fx, "Plan conflict", 1);
    let mut r = runner_for(&fx, flow_tools(&fx, &id), flow_env(&fx));
    r.tick(util::now_ms());
    let x = run(&fx, &id);
    assert_eq!(
        (x.state.as_str(), x.stage.as_str()),
        ("blocked", "plan"),
        "{x:?}"
    );
    let reason = x.reason.unwrap_or_default();
    assert!(
        reason.contains("hub .dtech-aidlc/templates/plan.md")
            && reason.contains(&format!("## {heading}")),
        "{reason}"
    );
    assert_eq!(calls(&fx), 0);
    assert!(!fx.hub.join(".dtech-aidlc/worktrees").join(&id).exists());
}

// ---- A driven session: the `session` mode of the fake, whose events come from the test. ----

/// Lets the running fake print `events`, one JSON line each.
fn emit(fx: &Fx, events: &[Value]) {
    let dir = fx.dir.join("events");
    std::fs::create_dir_all(&dir).unwrap();
    let n = std::fs::read_dir(&dir).unwrap().count();
    let text: String = events.iter().map(|e| format!("{e}\n")).collect();
    let tmp = fx.dir.join("event.tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(tmp, dir.join(n.to_string())).unwrap();
}

fn stdin_lines(fx: &Fx) -> Vec<Value> {
    stdin_of(fx, 1)
}

/// What call `n` read from stdin so far.
fn stdin_of(fx: &Fx, n: usize) -> Vec<Value> {
    std::fs::read_to_string(fx.dir.join(format!("calls/{n}/stdin.log")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Waits for `check`, for at most 10 s.
fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let t = Instant::now();
    while !check() {
        assert!(t.elapsed() < Duration::from_secs(10), "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn stdin_until(fx: &Fx, lines: usize) -> Vec<Value> {
    wait_until("stdin lines", || stdin_lines(fx).len() >= lines);
    stdin_lines(fx)
}

fn stdin_closed(fx: &Fx) -> bool {
    fx.dir.join("calls/1/stdin.closed").exists()
}

fn system_event(subtype: &str, mut rest: Value) -> Value {
    rest["type"] = json!("system");
    rest["subtype"] = json!(subtype);
    rest
}

fn subagent_starts(id: &str) -> Value {
    system_event(
        "task_started",
        json!({"task_id": id, "task_type": "local_agent", "is_backgrounded": false,
            "subagent_type": "builder"}),
    )
}

fn subagent_ends(id: &str) -> Value {
    system_event(
        "task_notification",
        json!({"task_id": id, "status": "completed"}),
    )
}

fn result_event() -> Value {
    json!({"type": "result", "subtype": "success"})
}

/// The stored session view.
fn view(fx: &Fx, id: &str) -> Value {
    session_live::load(&fx.hub, id)
        .unwrap()
        .map_or(Value::Null, |r| r.view)
}

fn agents(fx: &Fx, id: &str) -> Vec<String> {
    let v = view(fx, id);
    let agents = v["agents"].as_array().cloned().unwrap_or_default();
    agents
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A hub with one running driven session, started at the returned time.
fn driven() -> (Fx, String, Runner, i64) {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "session"), base_env(&fx));
    let t0 = util::now_ms();
    r.tick(t0);
    stdin_until(&fx, 1);
    (fx, id, r, t0)
}

/// Ticks at `now` until `check` holds: the fake's events arrive in real time.
fn tick_until(r: &mut Runner, now: i64, what: &str, mut check: impl FnMut() -> bool) {
    wait_until(what, || {
        r.tick(now);
        check()
    });
}

/// R4, AC4: with a subagent active at the first `result`, stdin stays open until the next one.
#[test]
fn session_stdin_stays_open_for_an_active_subagent_until_the_next_result() {
    let (fx, id, mut r, t0) = driven();
    emit(&fx, &[subagent_starts("a1"), result_event()]);
    tick_until(&mut r, t0 + 1, "subagent listed", || {
        agents(&fx, &id) == ["main", "a1"]
    });
    // The `result` is in the same write as the subagent's start.
    r.tick(t0 + 300_000);
    assert!(!stdin_closed(&fx), "closed while a subagent works");

    emit(&fx, &[subagent_ends("a1"), system_event("init", json!({}))]);
    tick_until(&mut r, t0 + 300_001, "subagent gone", || {
        agents(&fx, &id) == ["main"]
    });
    r.tick(t0 + 900_000);
    assert!(!stdin_closed(&fx), "closed during the second turn");

    emit(&fx, &[result_event()]);
    tick_until(&mut r, t0 + 900_001, "stdin closed", || stdin_closed(&fx));
    tick_until_exit(&mut r, &fx, &id);
    assert_eq!(view(&fx, &id)["state"], "ended");
}

/// AC4: with no second `result`, stdin closes 60 s after the last subagent ended, not after the
/// first `result`.
#[test]
fn session_without_a_second_result_closes_60_s_after_the_last_subagent() {
    let (fx, id, mut r, t0) = driven();
    emit(&fx, &[subagent_starts("a1"), result_event()]);
    tick_until(&mut r, t0 + 1, "subagent listed", || {
        agents(&fx, &id).len() == 2
    });
    let ended = t0 + 200_000;
    emit(&fx, &[subagent_ends("a1")]);
    tick_until(&mut r, ended, "subagent gone", || {
        agents(&fx, &id).len() == 1
    });
    r.tick(ended + 59_000);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!stdin_closed(&fx), "closed before the 60 s passed");
    tick_until(&mut r, ended + 60_000, "stdin closed", || stdin_closed(&fx));
    tick_until_exit(&mut r, &fx, &id);
}

/// AC1, AC2: the runner asks for the window and shows state, model and compactions.
#[test]
fn session_view_shows_state_model_and_window() {
    let (fx, id, mut r, t0) = driven();
    emit(&fx, &[system_event("init", json!({"model": "claude-x"}))]);
    let ask = stdin_until(&fx, 2)[1].clone();
    assert_eq!(ask["request"], json!({"subtype": "get_context_usage"}));
    emit(
        &fx,
        &[
            json!({"type": "control_response", "response": {"subtype": "success",
                "request_id": ask["request_id"], "response": {"rawMaxTokens": 1_000_000}}}),
            system_event("status", json!({"status": "compacting"})),
        ],
    );
    tick_until(&mut r, t0 + 1_000, "compacting", || {
        view(&fx, &id)["state"] == "compacting"
    });
    let v = view(&fx, &id);
    let main = &v["agents"][0];
    assert_eq!(
        (&main["model"], &main["window"], &main["tokens"]),
        (&json!("claude-x"), &json!(1_000_000), &Value::Null)
    );
    assert_eq!(v["session"].as_str(), run(&fx, &id).session.as_deref());
    r.shutdown();
    assert_eq!(view(&fx, &id)["state"], "ended");
}

/// A person's pause and a restart of the app both end the shown session.
#[test]
fn session_view_ends_with_pause_and_recover() {
    let (fx, id, mut r, t0) = driven();
    runner::pause(&fx.hub, &id, t0).unwrap();
    r.tick(t0 + 1);
    assert_eq!(view(&fx, &id)["state"], "ended");

    session_live::update(&fx.hub, &id, |row| row.view["state"] = json!("running")).unwrap();
    runner_for(&fx, fake(&fx, ""), base_env(&fx)).recover();
    assert_eq!(view(&fx, &id)["state"], "ended");
}

// ---- Compaction on request, against the driven session. ----

/// Adds one row to the transcript of `agent` (`main` or a task id).
fn transcript(fx: &Fx, id: &str, agent: &str, row: Value) {
    let session = run(fx, id).session.unwrap();
    let project = fx.dir.join("userhome/.claude/projects/p");
    let file = match agent {
        "main" => project.join(format!("{session}.jsonl")),
        a => project.join(format!("{session}/subagents/agent-{a}.jsonl")),
    };
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let main = project.join(format!("{session}.jsonl"));
    if !main.exists() {
        std::fs::write(main, "").unwrap();
    }
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    std::fs::write(file, format!("{old}{row}\n")).unwrap();
}

fn responds(fx: &Fx, id: &str, agent: &str, tokens: u64) {
    let usage = json!({"input_tokens": tokens, "cache_read_input_tokens": 0,
        "cache_creation_input_tokens": 0});
    let message = json!({"id": util::uuid_v4().unwrap(), "model": "claude-x", "usage": usage});
    transcript(
        fx,
        id,
        agent,
        json!({"type": "assistant", "message": message}),
    );
}

fn compacts(fx: &Fx, id: &str, agent: &str) {
    transcript(
        fx,
        id,
        agent,
        json!({"type": "system", "subtype": "compact_boundary",
            "compactMetadata": {"preTokens": 90_000, "postTokens": 3_000}}),
    );
}

fn answer(request: &Value, ok: bool) -> Value {
    let subtype = if ok { "success" } else { "error" };
    json!({"type": "control_response", "response": {"subtype": subtype,
        "request_id": request["request_id"], "response": {"rawMaxTokens": 1_000_000},
        "error": "unsupported"}})
}

/// The override requests the session got so far: each percent with its message.
fn overrides(fx: &Fx) -> Vec<(String, Value)> {
    let lines = stdin_lines(fx);
    let percent = |l: &Value| {
        let env = &l["request"]["settings"]["env"];
        env["CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"]
            .as_str()
            .map(str::to_owned)
    };
    lines
        .iter()
        .filter_map(|l| Some((percent(l)?, l.clone())))
        .collect()
}

fn request(fx: &Fx, id: &str) -> Value {
    session_live::load(&fx.hub, id).unwrap().unwrap().request
}

/// A driven session with a known window whose main agent (and subagent `a1` when `subagent`) has
/// 100,000 tokens, and an open compaction request that was sent to it.
fn requested(subagent: bool) -> (Fx, String, Runner, i64) {
    let (fx, id, mut r, t0) = driven();
    let ask = stdin_until(&fx, 2)[1].clone();
    let mut events = vec![
        system_event("init", json!({"model": "claude-x"})),
        answer(&ask, true),
    ];
    responds(&fx, &id, "main", 100_000);
    if subagent {
        events.push(subagent_starts("a1"));
        responds(&fx, &id, "a1", 100_000);
    }
    emit(&fx, &events);
    let agent = usize::from(subagent);
    tick_until(&mut r, t0, "tokens and window known", || {
        let a = &view(&fx, &id)["agents"][agent];
        a["tokens"] == 100_000 && a["window"] == 1_000_000
    });
    session_live::request_compact(&fx.hub, &id, t0).unwrap();
    r.tick(t0);
    wait_until("override sent", || overrides(&fx).len() == 1);
    assert_eq!(overrides(&fx)[0].0, "5");
    assert_eq!(
        view(&fx, &id)["agents"][agent]["state"],
        "compact requested"
    );
    (fx, id, r, t0)
}

/// Lets the program accept the override and the runner see it.
fn accept_override(fx: &Fx) {
    emit(fx, &[answer(&overrides(fx)[0].1, true)]);
    std::thread::sleep(Duration::from_millis(200));
}

/// The last `result`, the closed stdin and the end of the stage's session.
fn finishes(fx: &Fx, id: &str, r: &mut Runner, now: i64) {
    emit(fx, &[result_event()]);
    tick_until(r, now, "stdin closed", || stdin_closed(fx));
    tick_until_exit(r, fx, id);
}

/// AC2, AC4: a target compacts, 100 follows, and the row has the numbers and the agent's name.
#[test]
fn compact_subagent_is_undone_and_done_with_its_numbers() {
    let (fx, id, mut r, t0) = requested(true);
    let before = run(&fx, &id);
    accept_override(&fx);
    compacts(&fx, &id, "a1");
    tick_until(&mut r, t0 + 1_000, "undo sent", || {
        overrides(&fx).last().unwrap().0 == "100"
    });
    assert_eq!(request(&fx, &id)["state"], "requested", "not yet confirmed");
    assert_eq!(view(&fx, &id)["agents"][1]["compactions"], 1);
    emit(&fx, &[answer(&overrides(&fx)[1].1, true)]);
    tick_until(&mut r, t0 + 2_000, "done", || {
        request(&fx, &id)["state"] == "done"
    });
    let done = request(&fx, &id);
    assert_eq!(
        done["compacted"],
        json!([{"name": "builder", "before": 90_000, "after": 3_000}])
    );
    assert!(done["note"].is_null(), "{done}");
    assert_eq!(run(&fx, &id), before, "the run state never changes");
    emit(&fx, &[subagent_ends("a1")]);
    finishes(&fx, &id, &mut r, t0 + 3_000);
}

/// AC4: the program rejects the control request; the stage goes on and no undo is sent.
#[test]
fn compact_rejected_fails_with_the_reason_and_the_stage_finishes() {
    let (fx, id, mut r, t0) = requested(false);
    emit(&fx, &[answer(&overrides(&fx)[0].1, false)]);
    tick_until(&mut r, t0 + 1_000, "failed", || {
        request(&fx, &id)["state"] == "failed"
    });
    let why = |fx: &Fx| request(fx, &id)["reason"].as_str().unwrap().to_owned();
    assert!(why(&fx).contains("does not accept"), "{}", why(&fx));
    assert_eq!(overrides(&fx).len(), 1);
    let again = session_live::request_compact(&fx.hub, &id, t0 + 2_000).unwrap_err();
    assert_eq!(again.status, 409);
    assert_eq!(run(&fx, &id).state, "running");
    finishes(&fx, &id, &mut r, t0 + 3_000);
}

/// AC4: no compaction in 10 minutes (test clock).
#[test]
fn compact_without_compaction_is_undone_after_10_minutes() {
    let (fx, id, mut r, t0) = requested(false);
    accept_override(&fx);
    r.tick(t0 + 599_000);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(overrides(&fx).len(), 1);
    tick_until(&mut r, t0 + 600_000, "undo sent", || {
        overrides(&fx).last().unwrap().0 == "100"
    });
    emit(&fx, &[answer(&overrides(&fx)[1].1, true)]);
    tick_until(&mut r, t0 + 601_000, "failed", || {
        request(&fx, &id)["state"] == "failed"
    });
    let why = request(&fx, &id)["reason"].as_str().unwrap().to_owned();
    assert!(why.contains("10 minutes"), "{why}");
    finishes(&fx, &id, &mut r, t0 + 602_000);
}

/// AC4: the main turn ends first and the undo is never answered: stdin closes 10 s after the 100.
#[test]
fn compact_unanswered_undo_closes_10_s_after_it_was_sent() {
    let (fx, id, mut r, t0) = requested(false);
    accept_override(&fx);
    emit(&fx, &[result_event()]);
    tick_until(&mut r, t0 + 1_000, "undo sent", || {
        overrides(&fx).last().unwrap().0 == "100"
    });
    r.tick(t0 + 10_900);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!stdin_closed(&fx), "closed before the 10 s passed");
    tick_until(&mut r, t0 + 11_000, "stdin closed", || stdin_closed(&fx));
    let row = request(&fx, &id);
    assert_eq!(row["state"], "failed");
    assert!(row["reason"].as_str().unwrap().contains("main turn ended"));
    assert!(row["note"].as_str().unwrap().contains("undo"), "{row}");
    tick_until_exit(&mut r, &fx, &id);
}

/// AC4: the target ends, no second `result` comes and the undo is not answered: the 60 s fallback
/// closes stdin the same way, with the override sent back to 100 first.
#[test]
fn compact_lowered_override_is_undone_before_the_60_s_fallback_closes() {
    let (fx, id, mut r, t0) = requested(true);
    accept_override(&fx);
    emit(&fx, &[result_event()]);
    std::thread::sleep(Duration::from_millis(200));
    r.tick(t0 + 500);
    assert_eq!(overrides(&fx).len(), 1, "the target still works");
    emit(&fx, &[subagent_ends("a1")]);
    tick_until(&mut r, t0 + 1_000, "undo sent", || {
        overrides(&fx).last().unwrap().0 == "100"
    });
    r.tick(t0 + 60_900);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!stdin_closed(&fx), "closed before the 60 s passed");
    tick_until(&mut r, t0 + 61_000, "stdin closed", || stdin_closed(&fx));
    let row = request(&fx, &id);
    assert_eq!(row["state"], "failed");
    assert!(row["note"].as_str().unwrap().contains("undo"), "{row}");
    tick_until_exit(&mut r, &fx, &id);
}

/// AC4: the main session is the target, but a subagent it starts then compacts first.
#[test]
fn compact_of_another_agent_is_undone_on_the_next_tick() {
    let (fx, id, mut r, t0) = requested(false);
    accept_override(&fx);
    emit(&fx, &[subagent_starts("late")]);
    responds(&fx, &id, "late", 60_000);
    tick_until(&mut r, t0 + 1_000, "subagent listed", || {
        agents(&fx, &id).len() == 2
    });
    compacts(&fx, &id, "late");
    r.tick(t0 + 2_000);
    wait_until("undo sent", || overrides(&fx).last().unwrap().0 == "100");
    r.shutdown();
    let row = request(&fx, &id);
    assert_eq!(
        (&row["state"], &row["compacted"][0]["name"]),
        (&json!("done"), &json!("builder"))
    );
}

/// AC4: the refusals of a request, which change neither the row nor the run.
#[test]
fn compact_request_refusals_change_nothing() {
    let (fx, id, mut r, t0) = requested(false);
    let refused = |fx: &Fx| {
        let before = (request(fx, &id), run(fx, &id));
        let e = session_live::request_compact(&fx.hub, &id, t0).unwrap_err();
        assert_eq!(e.status, 409);
        assert_eq!((request(fx, &id), run(fx, &id)), before);
        e.message
    };
    assert!(refused(&fx).contains("already requested"));
    r.shutdown();
    assert!(refused(&fx).contains("No hub session"));
    assert_eq!(
        request(&fx, &id)["state"],
        "failed",
        "it ended with the session"
    );

    let (fx, id, mut r, t0) = driven();
    responds(&fx, &id, "main", 39_999);
    tick_until(&mut r, t0, "tokens known", || {
        view(&fx, &id)["agents"][0]["tokens"] == 39_999
    });
    let e = session_live::request_compact(&fx.hub, &id, t0).unwrap_err();
    assert!(e.message.contains("40,000"), "{}", e.message);
    r.shutdown();
}

/// A stage that moved on ends its session after 10 s, also with a request open: the row still says
/// how the request ended.
#[test]
fn compact_request_ends_when_the_moved_stage_kills_its_session() {
    let (fx, id, mut r, t0) = requested(false);
    accept_override(&fx);
    intent::skip(&fx.hub, &id, "plan", "not needed").unwrap();
    r.tick(t0 + 1_000);
    assert_eq!(request(&fx, &id)["state"], "requested");
    r.tick(t0 + 11_000);
    wait_until("the killed session is seen", || {
        r.tick(t0 + 11_001);
        request(&fx, &id)["state"] == "failed"
    });
    let why = request(&fx, &id)["reason"].as_str().unwrap().to_owned();
    assert!(why.contains("session ended"), "{why}");
    r.shutdown();
}

/// AC12: the session can read the images and not change them, and it is recorded with the folders
/// it really uses.
#[test]
fn task_image_session_gets_the_folder_and_no_write() {
    use dtech_aidlc_core::images::{self, Owner};
    let fx = hub_fixture(&[]);
    let task = common::task_with_image(&fx.hub, "With an image");
    let id = task::add_intent(&fx.hub, "cli", &task, "A", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut env = base_env(&fx);
    env.push((
        "TMPDIR".into(),
        fx.dir.join("session-tmp").display().to_string(),
    ));
    let mut r = runner_for(&fx, fake(&fx, "exit1"), env);
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);

    let argv = call(&fx, 1).0;
    let folder = images::owner_folder(&fx.hub, Owner::Task(&task)).unwrap();
    let folder = folder.to_str().unwrap();
    assert!(
        argv.windows(2).any(|w| w == ["--add-dir", folder]),
        "{argv:?}"
    );
    let settings = std::fs::read_to_string(fx.dir.join("calls/1/settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    assert!(deny.contains(&json!(format!("Edit(/{folder}/**)"))));
    let recorded = images::sessions(&fx.hub, &task).unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(Some(&recorded[0].session), run(&fx, &id).session.as_ref());
    assert_eq!(recorded[0].config, fx.dir.join("userhome/.claude"));
    assert_eq!(recorded[0].tmp, fx.dir.join("session-tmp"));
}

/// AC17: no folder, no rule and no record; the settings file is byte for byte that of 2.41.0.
#[test]
fn session_without_images_starts_as_in_2_41_0() {
    let fx = hub_fixture(&[]);
    let id = add(&fx, "A", 1);
    let mut r = runner_for(&fx, fake(&fx, "exit1"), base_env(&fx));
    r.tick(util::now_ms());
    tick_until_exit(&mut r, &fx, &id);
    let argv = call(&fx, 1).0;
    let flags: Vec<&str> = argv
        .iter()
        .map(String::as_str)
        .filter(|a| a.starts_with('-') && !a.contains('\n'))
        .collect();
    assert_eq!(
        flags,
        [
            "-p",
            "--input-format",
            "--output-format",
            "--verbose",
            "--append-system-prompt",
            "--settings",
            "--agents",
            "--model",
            "--agent",
            "--strict-mcp-config",
            "--session-id"
        ]
    );
    let old = dtech_aidlc_core::spawn::settings_json(&fx.home, &fx.hub, "plan", &[]);
    let settings = std::fs::read_to_string(fx.dir.join("calls/1/settings.json")).unwrap();
    assert_eq!(settings, serde_json::to_string_pretty(&old).unwrap());
    let recorded = dtech_aidlc_core::images::sessions(&fx.hub, "t-0001").unwrap();
    assert_eq!(recorded, []);
}
